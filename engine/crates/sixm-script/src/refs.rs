//! Functions passed between resources. A function in a call's arguments or
//! results stays in the resource that made it (its owner), kept under a
//! number; the other side gets a function of its own that calls it there,
//! through the same [`Calls`], with the same limits as `call`. FiveM's
//! function references, for `exports` that take a callback or give back a
//! table of functions (ESX's shared object, an xPlayer's methods).
//!
//! A kept function is let go once every function that stands for it has
//! been collected (on its owner's next tick, even one that passes nothing
//! more), or with its owner when that stops. A resource keeps at most
//! [`REFS_MAX`] at once.
//!
//! Table keys that JSON has no place for, such as numbers with gaps, cross
//! in the same way ([`KEY`]).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Instant;

use mlua::{AnyUserData, Function, Lua, MultiValue, Table, Value, Variadic};

use crate::{Calls, Json};

/// How many functions one resource may have kept for the others at once.
/// Each is held for as long as another resource holds it: a script that
/// hands out a new function on every call and finds the others keep them
/// all is refused at this many, with an error for the call.
pub const REFS_MAX: usize = 16384;

/// How many let-go functions a resource takes off in one tick: enough to
/// clear [`REFS_MAX`] in a few ticks, few enough to cost a tick little.
pub(crate) const TIDY_PER_TICK: usize = 4096;

/// What our own keys in the JSON of a call begin with. A script's table with
/// such a key can't be passed, so one there is always one we made.
const OURS: &str = "\u{0}sixm:";

/// The key that marks a function.
const MARK: &str = "\u{0}sixm:function";

/// What comes before a key that is a number or a boolean, as JSON's keys are
/// text: `{ [2] = x }` crosses as `{"<KEY>2": x}`.
const KEY: &str = "\u{0}sixm:key:";

/// Registry names of a resource's kept functions (number -> function), the
/// numbers they have (function -> number), and the functions of others it
/// holds (function -> its [`Ticket`], weak keys).
const KEPT: &str = "sixm:refs:kept";
const NUMBERS: &str = "sixm:refs:numbers";
const HELD: &str = "sixm:refs:held";

/// One resource's side of it: what it keeps for the others, and what its
/// own calls need (its name, its time limit, its side's [`Calls`]).
pub(crate) struct Refs {
    pub(crate) name: String,
    pub(crate) deadline: Rc<Cell<Option<Instant>>>,
    pub(crate) calls: Rc<RefCell<Calls>>,
    next: Cell<u64>,
    /// Each kept function's number, and how many functions of other
    /// resources stand for it (or are on their way to).
    holders: RefCell<HashMap<u64, usize>>,
    /// Numbers whose last holder let go, taken off at the owner's next
    /// tick, [`lift`] or [`land`] ([`Refs::tidy`]).
    dropped: RefCell<Vec<u64>>,
}

impl Refs {
    pub(crate) fn new(
        lua: &Lua,
        name: &str,
        deadline: Rc<Cell<Option<Instant>>>,
        calls: Rc<RefCell<Calls>>,
    ) -> mlua::Result<Rc<Refs>> {
        lua.set_named_registry_value(KEPT, lua.create_table()?)?;
        lua.set_named_registry_value(NUMBERS, lua.create_table()?)?;
        let held = lua.create_table()?;
        let weak = lua.create_table()?;
        weak.raw_set("__mode", "k")?;
        held.set_metatable(Some(weak))?;
        lua.set_named_registry_value(HELD, held)?;
        Ok(Rc::new(Refs {
            name: name.to_owned(),
            deadline,
            calls,
            next: Cell::new(1),
            holders: RefCell::default(),
            dropped: RefCell::default(),
        }))
    }

    /// How many it keeps now.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> usize {
        self.holders.borrow().len()
    }

    /// One holder fewer of `id`. Called from another VM's garbage collector:
    /// `holders` is never borrowed across a call into Lua, and the last
    /// holder's function waits for [`Refs::tidy`], which runs in this one.
    fn let_go(&self, id: u64) {
        if let Ok(mut holders) = self.holders.try_borrow_mut() {
            if let Some(n) = holders.get_mut(&id).filter(|n| **n > 1) {
                *n -= 1;
                return;
            }
        }
        if let Ok(mut d) = self.dropped.try_borrow_mut() {
            d.push(id);
        }
    }

    /// Takes off at most `most` of what no one holds any more; the rest
    /// waits for the next time.
    pub(crate) fn tidy(&self, lua: &Lua, most: usize) -> mlua::Result<()> {
        let gone: Vec<u64> = {
            let mut dropped = self.dropped.borrow_mut();
            let n = dropped.len().min(most);
            dropped.drain(..n).collect()
        };
        if gone.is_empty() {
            return Ok(());
        }
        let (kept, numbers): (Table, Table) = (
            lua.named_registry_value(KEPT)?,
            lua.named_registry_value(NUMBERS)?,
        );
        for id in gone {
            let last = {
                let mut holders = self.holders.borrow_mut();
                match holders.get_mut(&id) {
                    Some(n) if *n > 1 => {
                        *n -= 1;
                        false
                    }
                    Some(_) => holders.remove(&id).is_some(),
                    None => false,
                }
            };
            if last {
                if let Value::Function(f) = kept.raw_get::<Value>(id)? {
                    numbers.raw_set(f, Value::Nil)?;
                }
                kept.raw_set(id, Value::Nil)?;
            }
        }
        Ok(())
    }

    /// `f`'s number, kept for one more holder.
    fn keep(&self, lua: &Lua, f: Function) -> mlua::Result<u64> {
        let numbers: Table = lua.named_registry_value(NUMBERS)?;
        if let Some(id) = numbers.raw_get::<Option<u64>>(&f)? {
            if let Some(n) = self.holders.borrow_mut().get_mut(&id) {
                *n += 1;
                return Ok(id);
            }
        }
        if self.holders.borrow().len() >= REFS_MAX {
            return Err(mlua::Error::runtime(format!(
                "{} already keeps {REFS_MAX} functions for other resources",
                self.name
            )));
        }
        let id = self.next.get();
        self.next.set(id + 1);
        let kept: Table = lua.named_registry_value(KEPT)?;
        kept.raw_set(id, &f)?;
        if let Err(e) = numbers.raw_set(f, id) {
            // Both or neither: in `kept` alone, `f` would never be let go.
            // Clearing a key the table already has needs no memory.
            let _ = kept.raw_set(id, Value::Nil);
            return Err(e);
        }
        self.holders.borrow_mut().insert(id, 1);
        Ok(id)
    }

    /// Kept function `id`, if it still is.
    pub(crate) fn kept_function(&self, lua: &Lua, id: u64) -> Option<Function> {
        lua.named_registry_value::<Table>(KEPT)
            .ok()?
            .raw_get(id)
            .ok()
    }
}

/// What a function standing for another resource's holds: whose and which.
/// Dropped (collected) is let go.
pub(crate) struct Ticket {
    pub(crate) name: String,
    pub(crate) owner: Weak<Refs>,
    pub(crate) id: u64,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.upgrade() {
            owner.let_go(self.id);
        }
    }
}

/// Values on their way from one resource to another: JSON in which a
/// function is `{MARK: i}`, the `i`th of `refs`, and a key that isn't text
/// has [`KEY`] before it. A function not taken off the other side (the call
/// was refused) is let go when this is dropped.
pub(crate) struct Passed {
    pub(crate) values: Vec<Json>,
    refs: Vec<Option<(Rc<Refs>, u64)>>,
}

impl Drop for Passed {
    fn drop(&mut self) {
        for (owner, id) in self.refs.drain(..).flatten() {
            owner.let_go(id);
        }
    }
}

/// `values` of the resource `me` (its `lua`) as [`Passed`]: its functions
/// are kept, a function that stands for another resource's passes on what
/// it stands for. The values are to be [`crate::within_call`] already.
pub(crate) fn lift(
    lua: &Lua,
    me: &Rc<Refs>,
    values: impl IntoIterator<Item = Value>,
) -> mlua::Result<Passed> {
    me.tidy(lua, usize::MAX)?;
    let mut passed = Passed {
        values: Vec::new(),
        refs: Vec::new(),
    };
    let held: Table = lua.named_registry_value(HELD)?;
    let mut swapped = Variadic::new();
    for v in values {
        let v = swap(lua, me, &held, &v, &mut passed.refs)?.unwrap_or(v);
        swapped.push(v);
    }
    passed.values = crate::to_json(lua, swapped)?;
    Ok(passed)
}

/// `v` with its functions put as markers and its keys as JSON has them, or
/// `None` if it goes as it is: a table is copied only when it can't.
fn swap(
    lua: &Lua,
    me: &Rc<Refs>,
    held: &Table,
    v: &Value,
    refs: &mut Vec<Option<(Rc<Refs>, u64)>>,
) -> mlua::Result<Option<Value>> {
    match v {
        Value::Function(f) => {
            let held_for = held.raw_get::<Option<AnyUserData>>(f)?;
            let theirs = held_for
                .map(|t| t.borrow_scoped::<Rc<Ticket>, _>(|t| (t.owner.upgrade(), t.id)))
                .transpose()?;
            let entry = match theirs {
                // Another's (still running): they hold one more of it.
                Some((Some(owner), id)) if owner.holders.borrow().contains_key(&id) => {
                    if let Some(n) = owner.holders.borrow_mut().get_mut(&id) {
                        *n += 1;
                    }
                    (owner, id)
                }
                // Its own, or one whose owner has gone (calling it says so).
                _ => (me.clone(), me.keep(lua, f.clone())?),
            };
            // On `refs` at once: if its marker can't be made (out of
            // memory), the `Passed` lets go of the holder counted above.
            let i = refs.len();
            refs.push(Some(entry));
            let marker = lua.create_table()?;
            marker.raw_set(MARK, i)?;
            Ok(Some(Value::Table(marker)))
        }
        Value::Table(t) => {
            // JSON has lists, whose keys are 1 to `len`, and objects, whose
            // keys are text: it would leave out or refuse any other.
            let len = t.raw_len();
            let mut fits = true;
            let mut copy: Option<Table> = None;
            for pair in t.pairs::<Value, Value>() {
                let (k, x) = pair?;
                fits &= match &k {
                    Value::Integer(i) => (1..=len as mlua::Integer).contains(i),
                    Value::String(text) if text.as_bytes().starts_with(OURS.as_bytes()) => {
                        return Err(mlua::Error::runtime(
                            "a table with a key sixm keeps for itself",
                        ));
                    }
                    Value::String(_) => len == 0,
                    _ => false,
                };
                let Some(y) = swap(lua, me, held, &x, refs)? else {
                    continue;
                };
                let c = match &copy {
                    Some(c) => c,
                    None => {
                        // As long as the list is, holes and all.
                        let c = lua.create_table_with_capacity(len, 0)?;
                        c.set_metatable(t.metatable())?;
                        for pair in t.pairs::<Value, Value>() {
                            let (k, x) = pair?;
                            c.raw_set(k, x)?;
                        }
                        copy.insert(c)
                    }
                };
                c.raw_set(k, y)?;
            }
            if !fits {
                let c = lua.create_table()?;
                for pair in copy.as_ref().unwrap_or(t).pairs::<Value, Value>() {
                    let (k, x) = pair?;
                    c.raw_set(key_as_text(lua, k)?, x)?;
                }
                copy = Some(c);
            }
            Ok(copy.map(Value::Table))
        }
        _ => Ok(None),
    }
}

/// Key `k` as text ([`KEY`]). One that is neither a number nor a boolean is
/// itself: JSON takes text and refuses the rest.
fn key_as_text(lua: &Lua, k: Value) -> mlua::Result<Value> {
    let text = match k {
        Value::Integer(i) => format!("{KEY}{i}"),
        Value::Number(n) => format!("{KEY}{n}"),
        Value::Boolean(b) => format!("{KEY}{b}"),
        k => return Ok(k),
    };
    Ok(Value::String(lua.create_string(text)?))
}

/// The number or boolean that `text`, a key in the JSON of a call, stands
/// for, if it does ([`KEY`]).
pub(crate) fn key(text: &str) -> Option<Value> {
    match text.strip_prefix(KEY)? {
        "true" => Some(Value::Boolean(true)),
        "false" => Some(Value::Boolean(false)),
        n => n.parse().ok().map(Value::Number),
    }
}

/// `passed` as values of the resource `me` (its `lua`): a function of its
/// own is itself again, another's a function that calls it there.
pub(crate) fn land(lua: &Lua, me: &Rc<Refs>, mut passed: Passed) -> mlua::Result<MultiValue> {
    me.tidy(lua, usize::MAX)?;
    let values = std::mem::take(&mut passed.values);
    let mut out = MultiValue::new();
    for v in &values {
        let mut function = |lua: &Lua, i: usize| {
            let Some((owner, id)) = passed.refs.get_mut(i).and_then(Option::take) else {
                return Ok(Value::Nil);
            };
            if Rc::ptr_eq(&owner, me) {
                // Back home: the holder that carried it is gone.
                let f = me.kept_function(lua, id);
                me.let_go(id);
                return Ok(f.map_or(Value::Nil, Value::Function));
            }
            stand_in(lua, me, &owner, id).map(Value::Function)
        };
        out.push_back(crate::to_lua_with(lua, v, &mut Some(&mut function))?);
    }
    Ok(out)
}

/// A function of `me` that calls `owner`'s function `id`.
fn stand_in(lua: &Lua, me: &Rc<Refs>, owner: &Rc<Refs>, id: u64) -> mlua::Result<Function> {
    let ticket = Rc::new(Ticket {
        name: owner.name.clone(),
        owner: Rc::downgrade(owner),
        id,
    });
    let (holder, t) = (Rc::downgrade(me), ticket.clone());
    let f = lua.create_function(move |lua, args: Variadic<Value>| {
        let Some(me) = holder.upgrade() else {
            return Err(mlua::Error::runtime("this resource has stopped"));
        };
        let hub = me.calls.borrow().clone();
        hub.call_ref(lua, &me, &t, args)
            .map_err(mlua::Error::runtime)
    })?;
    lua.named_registry_value::<Table>(HELD)?
        .raw_set(&f, lua.create_any_userdata(ticket)?)?;
    Ok(f)
}

/// The index a marker gives, if `o` is one.
pub(crate) fn marker(o: &serde_json::Map<String, Json>) -> Option<usize> {
    if o.len() != 1 {
        return None;
    }
    o.get(MARK)?
        .as_f64()
        .filter(|n| *n >= 0.0 && n.fract() == 0.0)
        .map(|n| n as usize)
}
