-- Menus and dialogs any resource in this game can open, drawn by this
-- resource's page (ui/): a context menu (rows to click, sub-menus with a back
-- button), a list menu (rows moved through with the keys, drawn only: the
-- keyboard stays with the game and the resource that opened it reads it), a
-- form of inputs and a confirm box. The FiveM layer's ox_lib menus and
-- dialogs (lib.showContext, lib.showMenu, lib.inputDialog, lib.alertDialog)
-- use it; a resource of its own can too, with `call("dialogs", ...)`:
--
--   show(owner, view)        the view on screen, in place of the last one:
--                            its id, or nil and why
--   update(owner, id, view)  the same view drawn again with new contents
--   take(owner, id)          {open, answers}: what the player did since the
--                            last take; open is false once the view is gone
--   hide(owner, id)          takes the view away
--
-- `owner` is the calling resource's name. One view is on screen at a time;
-- a new one (any resource's) closes the last, whose owner reads open=false.
-- The answers are `{kind="pick", index}`, `{kind="back"}`, `{kind="close"}`
-- (a context menu), `{kind="submit", values={{row, value}, ...}}`,
-- `{kind="cancel"}` (a form) and `{kind="confirm"}` or `{kind="cancel"}`
-- (a confirm box). Checked here against the view before they are kept.

local strings = if type(locale) == "table" then locale.strings else nil

local KINDS = { context = true, menu = true, input = true, alert = true }
-- The views shown and not yet taken after they went; a few at most.
local views: { [number]: any } = {}
local shown: number? = nil
local next_id = 0
-- The page has had the focus since the view opened.
local focused = false

-- The page's functions; a game without pages (none) shows nothing.
local function focus(keyboard: boolean, cursor: boolean)
	if type(SetNuiFocus) == "function" then SetNuiFocus(keyboard, cursor) end
end

local function words()
	if strings then
		local ok, w = pcall(strings)
		if ok and type(w) == "table" then return w end
	end
	return {}
end

local function send(id: number, view: any)
	return SendNUIMessage({ action = "open", id = id, view = view, text = words() })
end

-- The view on screen ends: the page closes and gives the focus back.
local function finish(id: number)
	local v = views[id]
	if v then v.open = false end
	if shown == id then
		shown, focused = nil, false
		SendNUIMessage({ action = "close" })
		focus(false, false)
	end
end

-- Views gone and never taken (their owner stopped asking) are let go.
local function tidy()
	local gone = {}
	for id, v in views do
		if not v.open then table.insert(gone, id) end
	end
	table.sort(gone)
	for i = 1, #gone - 16 do views[gone[i]] = nil end
end

local function mine(owner: any, id: any)
	local v = if type(id) == "number" then views[id] else nil
	if v and v.owner == owner then return v end
	return nil
end

provide("show", function(owner, view)
	if type(owner) ~= "string" or type(view) ~= "table" or not KINDS[view.kind] then
		return nil, "a view needs its owner and a kind (context, menu, input or alert)"
	end
	if type(SendNUIMessage) ~= "function" or type(RegisterNUICallback) ~= "function" then return nil, "this game has no pages" end
	next_id += 1
	local id = next_id
	if shown then finish(shown) end
	local ok, why = send(id, view)
	if ok == false then return nil, tostring(why) end
	views[id] = { owner = owner, view = view, open = true, answers = {} }
	shown, focused = id, false
	if view.kind == "menu" then
		focus(false, false)
	else
		if type(SetNuiFocusKeepInput) == "function" then SetNuiFocusKeepInput(false) end
		focus(true, true)
	end
	tidy()
	return id
end)

provide("update", function(owner, id, view)
	local v = mine(owner, id)
	if not v or not v.open or shown ~= id or type(view) ~= "table" or view.kind ~= v.view.kind then return false end
	v.view = view
	return send(id, view) ~= false
end)

provide("take", function(owner, id)
	local v = mine(owner, id)
	if not v then return { open = false, answers = {} } end
	local answers = v.answers
	v.answers = {}
	if not v.open then views[id] = nil end
	return { open = v.open, answers = answers }
end)

provide("hide", function(owner, id)
	local v = mine(owner, id)
	if not v then return false end
	finish(id)
	views[id] = nil
	return true
end)

-- A value from the form: words, a number, true/false or a list of words.
local function value_ok(x: any): boolean
	local k = type(x)
	if k == "string" then return #x <= 4000 end
	if k == "number" then return x == x and x ~= math.huge and x ~= -math.huge end
	if k == "boolean" then return true end
	if k ~= "table" or #x > 200 then return false end
	for _, e in x do
		if type(e) ~= "string" or #e > 200 then return false end
	end
	return true
end

-- What the page says the player did, as an answer to keep (and whether it
-- ends the view), or nil when the view can't have it.
local function answer_of(view: any, data: any): (any, boolean)
	local kind = data.kind
	if view.kind == "context" then
		if kind == "pick" then
			local options = if type(view.options) == "table" then view.options else {}
			local i = data.index
			local o = if type(i) == "number" and i % 1 == 0 then options[i] else nil
			if type(o) ~= "table" or o.disabled or o.readOnly then return nil, false end
			return { kind = "pick", index = i }, not o.stay
		elseif kind == "back" then
			if not view.back then return nil, false end
			return { kind = "back" }, false
		elseif kind == "close" then
			if view.close == false then return nil, false end
			return { kind = "close" }, true
		end
	elseif view.kind == "input" then
		if kind == "cancel" then
			if view.cancel == false then return nil, false end
			return { kind = "cancel" }, true
		elseif kind == "submit" then
			local rows = if type(view.rows) == "table" then view.rows else {}
			local values = {}
			for _, pair in (if type(data.values) == "table" then data.values else {}) do
				local i = if type(pair) == "table" then pair[1] else nil
				if type(i) ~= "number" or i % 1 ~= 0 or not rows[i] or not value_ok(pair[2]) then return nil, false end
				table.insert(values, { i, pair[2] })
			end
			return { kind = "submit", values = values }, true
		end
	elseif view.kind == "alert" then
		if kind == "confirm" then return { kind = "confirm" }, true end
		if kind == "cancel" and view.cancel then return { kind = "cancel" }, true end
	end
	return nil, false
end

local function answered(data: any, cb: any)
	local id = if type(data) == "table" then data.id else nil
	local v = if type(id) == "number" then views[id] else nil
	if not v or not v.open or shown ~= id then return cb({ ok = false }) end
	local a, ends = answer_of(v.view, data)
	if not a then return cb({ ok = false }) end
	table.insert(v.answers, a)
	if ends then finish(id) end
	cb({ ok = true })
end
if type(RegisterNUICallback) == "function" then RegisterNUICallback("answer", answered) end

-- The focus went elsewhere (F9 `nui release`, another page): the view is
-- left as the player would leave it, closed or cancelled.
on("tick", function()
	local id = shown
	if not id then return end
	local v = views[id]
	if not v or v.view.kind == "menu" or type(IsNuiFocused) ~= "function" then return end
	if IsNuiFocused() then
		focused = true
	elseif focused then
		local kind = v.view.kind
		table.insert(v.answers, { kind = if kind == "context" then "close" else "cancel" })
		finish(id)
	end
end)

-- The page came back after it was unloaded, or the player chose another
-- language: the view on screen again.
on("nui_ready", function(reloaded)
	if reloaded and shown then send(shown, views[shown].view) end
end)
on("locale_changed", function()
	if shown then send(shown, views[shown].view) end
end)

on("resource_stopping", function()
	if shown then focus(false, false) end
end)
