//! A sampling profiler for one thread of this process.

use std::ffi::c_void;
unsafe extern "system" {
    fn OpenThread(access: u32, inherit: i32, id: u32) -> *mut c_void;
    fn GetCurrentThreadId() -> u32;
    fn SuspendThread(h: *mut c_void) -> u32;
    fn ResumeThread(h: *mut c_void) -> u32;
    fn GetThreadContext(h: *mut c_void, c: *mut Context) -> i32;
}
/// `CONTEXT` of x64: flags at 0x30, `Rip` at 0xF8.
#[repr(C, align(16))]
struct Context([u8; 1232]);

pub fn this_thread() -> u32 {
    unsafe { GetCurrentThreadId() }
}

pub fn sample(id: u32, out: &mut Vec<usize>) {
    unsafe {
        let h = OpenThread(0x0002 | 0x0008, 0, id);
        if SuspendThread(h) == u32::MAX {
            return;
        }
        let mut c = Context([0; 1232]);
        c.0[0x30..0x34].copy_from_slice(&0x0010_0001u32.to_le_bytes());
        if GetThreadContext(h, &mut c) != 0 {
            out.push(usize::from_le_bytes(c.0[0xF8..0x100].try_into().unwrap()));
        }
        ResumeThread(h);
    }
}

/// Sample a thread until `stop` is set.
pub fn watch(id: u32, stop: std::sync::Arc<std::sync::atomic::AtomicBool>) -> std::thread::JoinHandle<Vec<usize>> {
    std::thread::spawn(move || {
        let mut out = Vec::with_capacity(100_000);
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            sample(id, &mut out);
            std::thread::sleep(std::time::Duration::from_micros(500));
        }
        out
    })
}

/// Print the functions and lines that were seen most often.
pub fn report(l: &[usize], depth: usize) {
    use std::collections::HashMap;
    let (mut lines, mut names): (HashMap<String, usize>, HashMap<String, usize>) = Default::default();
    for ip in l {
        let mut stack = Vec::new();
        backtrace::resolve(*ip as *mut _, |s| {
            let name = s.name().map_or("?".into(), |n| format!("{n:#}"));
            let short = name.split("::").collect::<Vec<_>>();
            let short = short[short.len().saturating_sub(2)..].join("::");
            let file = s.filename().and_then(|f| f.file_name()).map_or(String::new(), |f| f.to_string_lossy().into_owned());
            stack.push((short, format!("{file}:{}", s.lineno().unwrap_or(0))));
        });
        if let Some(f) = stack.last() {
            *names.entry(f.0.clone()).or_default() += 1;
        }
        let k: Vec<String> = stack.iter().take(depth).map(|s| format!("{} {}", s.0, s.1)).collect();
        *lines.entry(k.join(" < ")).or_default() += 1;
    }
    for (what, m) in [("functions", names), ("lines", lines)] {
        println!("== {what} ({} samples)", l.len());
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        for (k, c) in v.iter().take(45) {
            println!("{:5.1}%  {k}", *c as f64 * 100.0 / l.len() as f64);
        }
    }
}
