//! Plays through an installed ASIO driver (Windows), because consoles often show all their
//! channels only there. The interface is declared here; no Steinberg SDK code is used or shipped.
#![allow(non_snake_case)]
use crate::sound::Player;
use std::ffi::{c_char, c_void, CStr};
use std::ptr::{null_mut, NonNull};
use std::sync::atomic::{AtomicPtr, Ordering};

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid(u32, u16, u16, [u8; 8]);

#[repr(C)]
struct BufferInfo {
    is_input: i32,
    channel: i32,
    buffers: [*mut c_void; 2],
}

#[repr(C)]
struct ChannelInfo {
    channel: i32,
    is_input: i32,
    is_active: i32,
    group: i32,
    sample_type: i32,
    name: [c_char; 32],
}

#[repr(C)]
struct Callbacks {
    switch: extern "system" fn(i32, i32),
    rate_changed: extern "system" fn(f64),
    message: extern "system" fn(i32, i32, *mut c_void, *mut f64) -> i32,
    switch_time: extern "system" fn(*mut c_void, i32, i32) -> *mut c_void,
}

type This = *mut Raw;
#[repr(C)]
struct Raw {
    vt: *const Vtable,
}
#[repr(C)]
struct Vtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(This) -> u32,
    init: unsafe extern "system" fn(This, *mut c_void) -> i32,
    driver_name: usize,
    driver_version: usize,
    error_message: unsafe extern "system" fn(This, *mut c_char),
    start: unsafe extern "system" fn(This) -> i32,
    stop: unsafe extern "system" fn(This) -> i32,
    channels: unsafe extern "system" fn(This, *mut i32, *mut i32) -> i32,
    latencies: unsafe extern "system" fn(This, *mut i32, *mut i32) -> i32,
    buffer_size: unsafe extern "system" fn(This, *mut i32, *mut i32, *mut i32, *mut i32) -> i32,
    can_rate: usize,
    rate: unsafe extern "system" fn(This, *mut f64) -> i32,
    set_rate: usize,
    clock_sources: usize,
    set_clock: usize,
    position: usize,
    channel_info: unsafe extern "system" fn(This, *mut ChannelInfo) -> i32,
    create: unsafe extern "system" fn(This, *mut BufferInfo, i32, i32, *const Callbacks) -> i32,
    dispose: unsafe extern "system" fn(This) -> i32,
    control_panel: usize,
    future: usize,
    output_ready: unsafe extern "system" fn(This) -> i32,
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitialize(reserved: *mut c_void) -> i32;
    fn CoCreateInstance(class: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid, out: *mut This) -> i32;
    fn CLSIDFromString(text: *const u16, out: *mut Guid) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn GetDesktopWindow() -> *mut c_void;
}

/// Installed drivers: (name, class id).
pub fn drivers() -> Vec<(String, String)> {
    let Ok(out) = std::process::Command::new("reg").args(["query", r"HKLM\SOFTWARE\ASIO", "/s"]).output() else { return vec![] };
    parse_registry(&String::from_utf8_lossy(&out.stdout))
}

fn parse_registry(text: &str) -> Vec<(String, String)> {
    let mut name = String::new();
    let mut found = Vec::new();
    for line in text.lines() {
        if line.starts_with("HKEY") {
            name = line.trim().rsplit('\\').next().unwrap_or_default().to_string();
        } else if let Some(id) = line.trim().strip_prefix("CLSID").and_then(|r| r.split_whitespace().nth(1)) {
            found.push((name.clone(), id.to_string()));
        }
    }
    found
}

/// How to write a sample: bytes per sample, or `None` for a layout this test does not know.
fn width(sample_type: i32) -> Option<usize> {
    match sample_type {
        16 => Some(2),      // 16-bit
        17 => Some(3),      // 24-bit packed
        18 | 19 => Some(4), // 32-bit integer, 32-bit float
        _ => None,
    }
}

unsafe fn put(at: *mut u8, sample_type: i32, v: f32) {
    let v = v.clamp(-1.0, 1.0);
    match sample_type {
        16 => at.cast::<[u8; 2]>().write_unaligned(((v * 32_767.0) as i16).to_le_bytes()),
        17 => {
            let b = ((v * 8_388_607.0) as i32).to_le_bytes();
            at.cast::<[u8; 3]>().write_unaligned([b[0], b[1], b[2]]);
        }
        18 => at.cast::<[u8; 4]>().write_unaligned(((v as f64 * 2_147_483_647.0) as i32).to_le_bytes()),
        _ => at.cast::<[u8; 4]>().write_unaligned(v.to_le_bytes()),
    }
}

struct Active {
    driver: This,
    player: Player,
    frames: usize,
    /// Per output channel: its two buffers and sample type.
    outputs: Vec<([*mut c_void; 2], i32)>,
    signal_ready: bool,
}

static ACTIVE: AtomicPtr<Active> = AtomicPtr::new(null_mut());

extern "system" fn on_switch(index: i32, _direct: i32) {
    let Some(mut active) = NonNull::new(ACTIVE.load(Ordering::Acquire)) else { return };
    // SAFETY: set only while the driver runs; the driver never runs two callbacks at once.
    let a = unsafe { active.as_mut() };
    a.player.tick(a.frames);
    for (c, (buffers, kind)) in a.outputs.iter().enumerate() {
        let Some(w) = width(*kind) else { continue };
        let base = buffers[(index & 1) as usize].cast::<u8>();
        for i in 0..a.frames {
            unsafe { put(base.add(i * w), *kind, a.player.sample(i, c)) };
        }
    }
    a.player.advance(a.frames);
    if a.signal_ready {
        unsafe { ((*(*a.driver).vt).output_ready)(a.driver) };
    }
}
extern "system" fn on_switch_time(time: *mut c_void, index: i32, direct: i32) -> *mut c_void {
    on_switch(index, direct);
    time
}
extern "system" fn on_rate(_rate: f64) {}
/// Tells the driver which questions we answer (1) and that we follow ASIO 2 (2).
extern "system" fn on_message(selector: i32, value: i32, _p: *mut c_void, _o: *mut f64) -> i32 {
    match selector {
        1 => (value == 1 || value == 2) as i32,
        2 => 2,
        _ => 0,
    }
}
static CALLBACKS: Callbacks = Callbacks { switch: on_switch, rate_changed: on_rate, message: on_message, switch_time: on_switch_time };

pub struct Driver {
    raw: This,
    pub inputs: usize,
    pub outputs: usize,
    pub rate: u32,
    pub frames: usize,
}

impl Driver {
    pub fn open(class_id: &str) -> Result<Self, String> {
        let text: Vec<u16> = class_id.encode_utf16().chain([0]).collect();
        let mut id = Guid(0, 0, 0, [0; 8]);
        let mut raw: This = null_mut();
        unsafe {
            CoInitialize(null_mut());
            if CLSIDFromString(text.as_ptr(), &mut id) < 0 {
                return Err("bad class id".into());
            }
            // ASIO drivers use their class id as the interface id.
            let hr = CoCreateInstance(&id, null_mut(), 1, &id, &mut raw);
            if hr < 0 || raw.is_null() {
                return Err(format!("driver did not load ({hr:#010x})"));
            }
            let mut d = Driver { raw, inputs: 0, outputs: 0, rate: 0, frames: 0 };
            let vt = &*(*raw).vt;
            if (vt.init)(raw, GetDesktopWindow()) == 0 {
                let mut text = [0 as c_char; 256];
                (vt.error_message)(raw, text.as_mut_ptr());
                text[255] = 0;
                return Err(format!("driver did not start: {} (is the console connected and on?)", CStr::from_ptr(text.as_ptr()).to_string_lossy()));
            }
            let (mut i, mut o, mut lo, mut hi, mut best, mut step, mut rate) = (0, 0, 0, 0, 0, 0, 0f64);
            for code in [(vt.channels)(raw, &mut i, &mut o), (vt.buffer_size)(raw, &mut lo, &mut hi, &mut best, &mut step), (vt.rate)(raw, &mut rate)] {
                if code != 0 {
                    return Err(format!("driver refused a question (code {code})"));
                }
            }
            (d.inputs, d.outputs, d.rate, d.frames) = (i.max(0) as usize, o.max(0) as usize, rate as u32, best.max(0) as usize);
            if d.rate == 0 || d.frames == 0 {
                return Err(format!("driver gave an unusable sample rate ({rate}) or buffer size ({best})"));
            }
            Ok(d)
        }
    }

    fn info(&self, channel: usize, input: bool) -> (String, i32) {
        let mut c = ChannelInfo { channel: channel as i32, is_input: input as i32, is_active: 0, group: 0, sample_type: -1, name: [0; 32] };
        unsafe {
            ((*(*self.raw).vt).channel_info)(self.raw, &mut c);
            c.name[31] = 0;
            (CStr::from_ptr(c.name.as_ptr()).to_string_lossy().to_string(), c.sample_type)
        }
    }

    pub fn channel_names(&self, input: bool) -> Vec<String> {
        (0..if input { self.inputs } else { self.outputs }).map(|c| self.info(c, input).0).collect()
    }

    /// Plays until `wait` returns. Returns the driver's (input, output) delay in samples.
    pub fn play(&self, player: Player, wait: impl FnOnce()) -> Result<(i32, i32), String> {
        let kinds: Vec<i32> = (0..self.outputs).map(|c| self.info(c, false).1).collect();
        if let Some(k) = kinds.iter().find(|k| width(**k).is_none()) {
            return Err(format!("sample type {k} is not supported by this test"));
        }
        let mut buffers: Vec<BufferInfo> = (0..self.outputs).map(|c| BufferInfo { is_input: 0, channel: c as i32, buffers: [null_mut(); 2] }).collect();
        unsafe {
            let vt = &*(*self.raw).vt;
            let code = (vt.create)(self.raw, buffers.as_mut_ptr(), buffers.len() as i32, self.frames as i32, &CALLBACKS);
            if code != 0 {
                return Err(format!("driver refused the buffers (code {code})"));
            }
            for (b, k) in buffers.iter().zip(&kinds) {
                let bytes = self.frames * width(*k).unwrap_or(0);
                b.buffers.iter().filter(|p| !p.is_null()).for_each(|p| p.cast::<u8>().write_bytes(0, bytes));
            }
            let mut delay = (0, 0);
            (vt.latencies)(self.raw, &mut delay.0, &mut delay.1);
            let outputs = buffers.iter().zip(&kinds).map(|(b, k)| (b.buffers, *k)).collect();
            let signal_ready = (vt.output_ready)(self.raw) == 0;
            let active = Box::into_raw(Box::new(Active { driver: self.raw, player, frames: self.frames, outputs, signal_ready }));
            ACTIVE.store(active, Ordering::Release);
            let code = (vt.start)(self.raw);
            if code == 0 {
                wait();
                (vt.stop)(self.raw);
            }
            ACTIVE.store(null_mut(), Ordering::Release);
            (vt.dispose)(self.raw); // after this the driver makes no more callbacks
            drop(Box::from_raw(active));
            if code != 0 {
                return Err(format!("driver did not start playing (code {code})"));
            }
            Ok(delay)
        }
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        unsafe { ((*(*self.raw).vt).release)(self.raw) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drivers_are_read_from_the_registry_listing() {
        let text = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\XDJ-XZ ASIO Driver\r\n    CLSID    REG_SZ    {ABC-1}\r\n    Description    REG_SZ    XDJ-XZ ASIO\r\n";
        assert_eq!(parse_registry(text), [("XDJ-XZ ASIO Driver".to_string(), "{ABC-1}".to_string())]);
    }

    #[test]
    fn samples_are_written_in_each_layout() {
        let mut b = [0u8; 4];
        unsafe {
            put(b.as_mut_ptr(), 16, 1.0);
            assert_eq!(b[..2], [0xff, 0x7f]);
            put(b.as_mut_ptr(), 17, -1.0);
            assert_eq!(b[..3], [0x01, 0x00, 0x80]);
            put(b.as_mut_ptr(), 18, 2.0); // clamped
            assert_eq!(b, [0xff, 0xff, 0xff, 0x7f]);
            put(b.as_mut_ptr(), 19, 0.5);
            assert_eq!(f32::from_le_bytes(b), 0.5);
        }
    }

    #[test]
    fn c_structs_have_the_driver_s_sizes() {
        assert_eq!(std::mem::size_of::<ChannelInfo>(), 52);
        #[cfg(target_pointer_width = "64")]
        assert_eq!((std::mem::size_of::<BufferInfo>(), std::mem::size_of::<Vtable>()), (24, 24 * 8));
    }
}
