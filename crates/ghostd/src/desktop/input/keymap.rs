use reis::{ei, event::Keymap};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::ptr::NonNull;

const XKB_V1: u32 = 1;
const XKB_OFFSET: u32 = 8;
const MAX_KEYMAP: u32 = 1024 * 1024;
const KEYCODE_MAX: u32 = 0x2ff;
pub(super) const CTRL: u32 = 0xffe3;
pub(super) const SHIFT: u32 = 0xffe1;

// GNOME already ships the runtime SONAME. Use its stable C ABI without
// requiring development headers or another Cargo dependency.
#[link(name = "libxkbcommon.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn xkb_context_new(flags: u32) -> *mut c_void;
    fn xkb_context_set_log_level(context: *mut c_void, level: u32);
    fn xkb_context_unref(context: *mut c_void);
    fn xkb_keymap_new_from_buffer(
        context: *mut c_void,
        bytes: *const c_char,
        len: usize,
        format: u32,
        flags: u32,
    ) -> *mut c_void;
    fn xkb_keymap_unref(keymap: *mut c_void);
    fn xkb_keymap_num_layouts(keymap: *mut c_void) -> u32;
    fn xkb_keymap_num_layouts_for_key(keymap: *mut c_void, key: u32) -> u32;
    fn xkb_keymap_min_keycode(keymap: *mut c_void) -> u32;
    fn xkb_keymap_max_keycode(keymap: *mut c_void) -> u32;
    fn xkb_keymap_mod_get_index(keymap: *mut c_void, name: *const c_char) -> u32;
    fn xkb_state_new(keymap: *mut c_void) -> *mut c_void;
    fn xkb_state_unref(state: *mut c_void);
    fn xkb_state_update_mask(
        state: *mut c_void,
        depressed: u32,
        latched: u32,
        locked: u32,
        group_depressed: u32,
        group_latched: u32,
        group_locked: u32,
    ) -> u32;
    fn xkb_state_key_get_one_sym(state: *mut c_void, key: u32) -> u32;
    fn xkb_keysym_to_utf32(symbol: u32) -> u32;

}

#[derive(Default)]
pub(super) struct Keys {
    codes: HashSet<u32>,
    groups: Vec<[HashMap<u32, u32>; 2]>,
}

impl Keys {
    pub fn read(map: &Keymap) -> Option<Self> {
        if map.type_ != ei::keyboard::KeymapType::Xkb || !(1..=MAX_KEYMAP).contains(&map.size) {
            return None;
        }
        let file = File::from(map.fd.try_clone().ok()?);
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = vec![0; map.size as usize];
        file.read_exact_at(&mut bytes, 0).ok()?;
        Self::parse(bytes.strip_suffix(&[0]).unwrap_or(&bytes))
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        // SAFETY: xkb owns the context, parsed map and state. Only scalar
        // keycodes and keysyms are retained after releasing those objects.
        unsafe {
            let context = NonNull::new(xkb_context_new(0))?;
            // Keep compositor keymap parser diagnostics out of Ghost's logs.
            xkb_context_set_log_level(context.as_ptr(), 0);
            let map = NonNull::new(xkb_keymap_new_from_buffer(
                context.as_ptr(),
                bytes.as_ptr().cast(),
                bytes.len(),
                XKB_V1,
                0,
            ));
            xkb_context_unref(context.as_ptr());
            let map = map?.as_ptr();
            let state = xkb_state_new(map);
            if state.is_null() {
                xkb_keymap_unref(map);
                return None;
            }
            let mut keys = Self::default();
            let min = xkb_keymap_min_keycode(map).max(XKB_OFFSET);
            let max = xkb_keymap_max_keycode(map).min(KEYCODE_MAX + XKB_OFFSET);
            let shift_mask = 1u32.checked_shl(xkb_keymap_mod_get_index(map, c"Shift".as_ptr()));
            for group in 0..xkb_keymap_num_layouts(map).min(32) {
                let mut maps = [HashMap::new(), HashMap::new()];
                for (symbols, mask) in maps.iter_mut().zip([Some(0), shift_mask]) {
                    let Some(mask) = mask else {
                        continue;
                    };
                    xkb_state_update_mask(state, mask, 0, 0, 0, 0, group);
                    for key in min..=max {
                        if xkb_keymap_num_layouts_for_key(map, key) == 0 {
                            continue;
                        }
                        let code = key - XKB_OFFSET;
                        keys.codes.insert(code);
                        let sym = xkb_state_key_get_one_sym(state, key);
                        if sym != 0 {
                            symbols.entry(sym).or_insert(code);
                            let scalar = xkb_keysym_to_utf32(sym);
                            // Normalize legacy non-Latin keysyms to their Unicode alias.
                            if scalar > 0xff {
                                symbols.entry(0x0100_0000 | scalar).or_insert(code);
                            }
                        }
                    }
                }
                keys.groups.push(maps);
            }
            xkb_state_unref(state);
            xkb_keymap_unref(map);
            Some(keys)
        }
    }

    pub fn contains(&self, code: u32) -> bool {
        self.codes.contains(&code)
    }

    pub fn symbol(&self, group: u32, symbol: u32, shifted: bool) -> Option<u32> {
        self.groups.get(group as usize)?[usize::from(shifted)]
            .get(&symbol)
            .copied()
    }
}
