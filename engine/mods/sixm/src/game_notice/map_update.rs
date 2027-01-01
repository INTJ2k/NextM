//! Suppress the stock "Map updated" card before it joins the HUD queue.
use larp_mod_api::Mod;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

// The stock type-12 wrapper calls its builder, which tail-jumps to POST.
// Its return address distinguishes that path from SixM's direct posts.
const STOCK_CARD_RETURN: usize = 0x44F_2371;
const FILTER: usize = super::POST.rva + 0x19;
const ACCEPT: usize = super::POST.rva + 0x35;
const ENTRY: [u8; 15] = [
    0x84, 0xc0, 0x75, 0x18, // test al,al; jne accept
    0x48, 0x8b, 0x06, 0x48, 0x89, 0xf1, 0xba, 1, 0, 0, 0, // prepare to free the record
];
const TITLE: &[u8] = b"map updated\0";
// The subtitle can start with a variable blip icon, followed by this text.
const BLIP_PREFIX: &[u8] = b"~blip_";
const DECORATED_TEXT: &[u8] = b"~ ~b~map~b~ updated\0";
static FILTER_STATE: OnceLock<Option<&'static AtomicUsize>> = OnceLock::new();

fn branch(code: &mut Vec<u8>, condition: u8) -> usize {
    code.extend([0x0f, condition, 0, 0, 0, 0]);
    code.len() - 4
}

fn land(code: &mut [u8], from: usize, to: usize) {
    let displacement = (to as i32 - from as i32 - 4).to_le_bytes();
    code[from..from + 4].copy_from_slice(&displacement);
}

/// Compare from R11 and stop at the first mismatch, including an early NUL.
fn compare_text(code: &mut Vec<u8>, text: &[u8], mismatch: &mut Vec<usize>) {
    for (index, byte) in text.iter().copied().enumerate() {
        code.extend([0x41, 0x8a, 0x43, index as u8]);
        if byte.is_ascii_lowercase() {
            code.extend([0x0c, 0x20]); // ASCII lowercase
        }
        code.extend([0x3c, byte]);
        mismatch.push(branch(code, 0x85));
    }
}

/// Leave R11 at the closing tilde of a blip tag with 1 to 10 decimal digits.
/// RCX is scratch here. Both exits reload it from RSI.
fn skip_blip_id(code: &mut Vec<u8>, mismatch: &mut Vec<usize>) {
    compare_text(code, BLIP_PREFIX, mismatch);
    code.extend([0x49, 0x83, 0xc3, BLIP_PREFIX.len() as u8, 0x31, 0xc9]);
    let next = code.len();
    code.extend([0x41, 0x8a, 0x03, 0x3c, b'~']); // byte at R11; closing tilde?
    let end = branch(code, 0x84);
    code.extend([0x2c, b'0', 0x3c, 9]);
    mismatch.push(branch(code, 0x87)); // unsigned above 9, including underflow
    code.extend([0xff, 0xc1, 0x83, 0xf9, 10]); // count the digit and cap the scan
    mismatch.push(branch(code, 0x87));
    code.extend([0x49, 0xff, 0xc3, 0xe9]); // advance R11 and repeat
    let again = code.len();
    code.extend([0; 4]);
    land(code, again, next);
    let closed = code.len();
    land(code, end, closed);
    code.extend([0x85, 0xc9]); // a tag must have at least one digit
    mismatch.push(branch(code, 0x84));
}

fn stub(state: usize, caller: usize, accept: usize, free: usize) -> Vec<u8> {
    // The preceding call returns the queue decision in AL. R10/R11 are
    // volatile and neither exit reads them before the next call or return.
    let mut code = vec![0x49, 0xbb]; // mov r11, state
    code.extend(state.to_le_bytes());
    code.extend([0x84, 0xc0]); // preserve the title's own rejection
    let already_rejected = branch(&mut code, 0x84);
    code.extend([0x49, 0x83, 0x3b, 0]); // cmp qword [r11], 0
    let mut keep = vec![branch(&mut code, 0x84)];
    code.extend([0x83, 0xfb, 12]); // ebx is the message type
    keep.push(branch(&mut code, 0x85));
    code.extend([0x49, 0xbb]); // mov r11, stock caller's return address
    code.extend(caller.to_le_bytes());
    code.extend([0x4c, 0x39, 0x5c, 0x24, 0x58]); // cmp [rsp+58h], r11
    keep.push(branch(&mut code, 0x85));
    let mut matched = Vec::new();
    for (field, decorated) in [
        (super::CARD_TITLE, false),
        (super::CARD_LINE, false),
        (super::CARD_LINE, true),
    ] {
        code.extend([0x4c, 0x8b, 0x9e]); // mov r11, [rsi+field]
        code.extend((field as u32).to_le_bytes());
        code.extend([0x4d, 0x85, 0xdb]);
        let mut mismatch = vec![branch(&mut code, 0x84)];
        if decorated {
            skip_blip_id(&mut code, &mut mismatch);
        }
        compare_text(
            &mut code,
            if decorated { DECORATED_TEXT } else { TITLE },
            &mut mismatch,
        );
        // Last comparison is equal on a complete match.
        matched.push(branch(&mut code, 0x84));
        let next = code.len();
        for offset in mismatch {
            land(&mut code, offset, next);
        }
    }
    let allow = code.len();
    code.extend(crate::crashfix::jump(accept));
    // Use the original rejection path so the game frees its own record.
    let reject = code.len();
    code.extend(&ENTRY[4..]);
    code.extend(crate::crashfix::jump(free));
    land(&mut code, already_rejected, reject);
    for offset in matched {
        land(&mut code, offset, reject);
    }
    for offset in keep {
        land(&mut code, offset, allow);
    }
    code
}

fn install(m: &Mod) -> Option<&'static AtomicUsize> {
    let base = crate::pool::title()?;
    let at = base + FILTER;
    let build = |state| {
        stub(
            state,
            base + STOCK_CARD_RETURN,
            base + ACCEPT,
            at + ENTRY.len(),
        )
    };
    if let Some(state) = crate::crashfix::previous_state(at, 2, build) {
        return Some(state);
    }
    if !super::holds(&super::POST)
        || !crate::pool::matches_code(STOCK_CARD_RETURN - 5, &[0xe8, 0x0f, 0, 0, 0, 0x90])
        || !crate::pool::matches_code(FILTER + ENTRY.len(), &[0xff, 0x10, 0x31, 0xc0])
        || !crate::pool::matches_code(ACCEPT, &[0xb8, 1, 0, 0, 0, 0x48, 0x89, 0xf1])
    {
        m.log("empty world: Map updated card filter unavailable on this title");
        return None;
    }
    let state = Box::leak(Box::new(AtomicUsize::new(0)));
    let status = crate::crashfix::install(
        "map updated card",
        at,
        &ENTRY,
        ENTRY.len(),
        &build(std::ptr::from_ref(state) as usize),
    );
    m.log(&format!("empty world: Map updated card filter: {status}"));
    (status == "the guard is in").then_some(state)
}

pub(crate) fn update(m: &Mod, enabled: bool) {
    if enabled {
        if let Some(state) = FILTER_STATE.get_or_init(|| install(m)) {
            state.store(1, Ordering::Release);
        }
    } else {
        clear();
    }
}

pub(crate) fn clear() {
    if let Some(Some(state)) = FILTER_STATE.get() {
        state.store(0, Ordering::Release);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::*;

    #[test]
    fn only_the_exact_stock_card_is_rejected_while_the_filter_is_on() {
        const STOCK_CALLER: usize = 7;
        const ACCEPT_EXIT: usize = 0x600;
        const REJECT_EXIT: usize = 0x620;
        let state = AtomicUsize::new(0);
        let mut record = [0u8; 0xc8];
        let mut run = |title: Option<&[u8]>, line: Option<&[u8]>, ty, allowed, caller, entry| {
            for (field, text) in [
                (super::super::CARD_TITLE, title),
                (super::super::CARD_LINE, line),
            ] {
                let pointer = text.map_or(0, |s| s.as_ptr() as usize);
                record[field..][..8].copy_from_slice(&pointer.to_le_bytes());
            }
            let entry: extern "system" fn(*const u8, u32, u32, usize) -> u32 =
                unsafe { std::mem::transmute(entry) };
            entry(record.as_ptr(), ty, allowed, caller)
        };
        // The synthetic frame supplies RSI, EBX, AL and the caller slot.
        // Both game exits are replaced with small return stubs in this page.
        unsafe {
            let page = VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
            .cast::<u8>();
            assert!(!page.is_null());
            let address = page as usize;
            let mut code = vec![
                0x56, 0x53, 0x48, 0x83, 0xec, 0x60, // save RSI/RBX and allocate a frame
                0x48, 0x89, 0xce, 0x89, 0xd3, 0x44, 0x89,
                0xc0, // mov rsi,rcx; mov ebx,edx; mov eax,r8d
                0x4c, 0x89, 0x4c, 0x24, 0x58, // mov [rsp+58h],r9
            ];
            code.extend(stub(
                std::ptr::from_ref(&state) as usize,
                STOCK_CALLER,
                address + ACCEPT_EXIT,
                address + REJECT_EXIT,
            ));
            assert!(code.len() < ACCEPT_EXIT);
            std::ptr::copy_nonoverlapping(code.as_ptr(), page, code.len());
            for (offset, result) in [(ACCEPT_EXIT, 1), (REJECT_EXIT, 0)] {
                let exit = [
                    0xb8, result, 0, 0, 0, 0x48, 0x83, 0xc4, 0x60, 0x5b, 0x5e, 0xc3,
                ];
                std::ptr::copy_nonoverlapping(exit.as_ptr(), page.add(offset), exit.len());
            }
            let target = Some(&b"Map Updated\0"[..]);
            let decorated = Some(&b"~BLIP_147972~ ~b~Map~b~ updated\0"[..]);
            let other_icon = Some(&b"~BLIP_168966~ ~b~Map~b~ updated\0"[..]);
            assert_eq!(run(target, None, 12, 1, STOCK_CALLER, address), 1);
            assert_eq!(run(Some(b"\0"), decorated, 12, 1, STOCK_CALLER, address), 1);
            state.store(1, Ordering::Relaxed);
            assert_eq!(run(target, None, 12, 1, STOCK_CALLER, address), 0);
            assert_eq!(run(Some(b"\0"), decorated, 12, 1, STOCK_CALLER, address), 0);
            assert_eq!(
                run(Some(b"\0"), other_icon, 12, 1, STOCK_CALLER, address),
                0
            );
            assert_eq!(run(None, decorated, 12, 1, 8, address), 1);
            assert_eq!(run(None, decorated, 11, 1, STOCK_CALLER, address), 1);
            for invalid in [
                &b"~BLIP_~ ~b~Map~b~ updated\0"[..],
                &b"~BLIP_12X~ ~b~Map~b~ updated\0"[..],
                &b"~BLIP_12345678901~ ~b~Map~b~ updated\0"[..],
                &b"~BLIP_123\0"[..],
            ] {
                assert_eq!(run(None, Some(invalid), 12, 1, STOCK_CALLER, address), 1);
            }
            assert_eq!(
                run(
                    None,
                    Some(b"~BLIP_4294967295~ ~b~Map~b~ updated\0"),
                    12,
                    1,
                    STOCK_CALLER,
                    address
                ),
                0
            );
            assert_eq!(
                run(
                    None,
                    Some(b"~BLIP_147972~ ~b~Map~b~ updated again\0"),
                    12,
                    1,
                    STOCK_CALLER,
                    address,
                ),
                1
            );
            assert_eq!(
                run(
                    None,
                    Some(b"~BLIP_147972~ ~b~Location~b~ discovered\0"),
                    12,
                    1,
                    STOCK_CALLER,
                    address,
                ),
                1
            );
            assert_eq!(
                run(Some(b"MAP UPDATED\0"), None, 12, 1, STOCK_CALLER, address),
                0
            );
            assert_eq!(
                run(
                    Some(b"Location discovered\0"),
                    target,
                    12,
                    1,
                    STOCK_CALLER,
                    address
                ),
                0
            );
            assert_eq!(run(target, None, 12, 1, 8, address), 1);
            assert_eq!(run(target, None, 11, 1, STOCK_CALLER, address), 1);
            assert_eq!(run(Some(b"Map\0"), None, 12, 1, STOCK_CALLER, address), 1);
            assert_eq!(
                run(
                    Some(b"Map updated again\0"),
                    None,
                    12,
                    1,
                    STOCK_CALLER,
                    address
                ),
                1
            );
            assert_eq!(run(None, None, 12, 1, STOCK_CALLER, address), 1);
            assert_eq!(run(None, None, 12, 0, STOCK_CALLER, address), 0);
            state.store(0, Ordering::Relaxed);
            assert_eq!(run(target, None, 12, 1, STOCK_CALLER, address), 1);
            assert_eq!(VirtualFree(page.cast(), 0, MEM_RELEASE), 1);
        }
    }
}
