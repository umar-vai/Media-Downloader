//! Keys that work whatever program is in front (F12 records and stops), while the recorder is
//! open.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// `mods`: 1 Alt, 2 Ctrl, 4 Shift, 8 Windows; `key`: Windows' virtual key, 0 for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Hotkey {
    pub mods: u32,
    pub key: u32,
}

impl Hotkey {
    pub fn label(&self) -> String {
        if self.key == 0 {
            return "None".into();
        }
        let mut s = String::new();
        for (bit, name) in [(2, "Ctrl+"), (4, "Shift+"), (1, "Alt+"), (8, "Win+")] {
            if self.mods & bit != 0 {
                s.push_str(name);
            }
        }
        match self.key {
            k @ 0x70..=0x87 => s.push_str(&format!("F{}", k - 0x6F)),
            k @ (0x30..=0x39 | 0x41..=0x5A) => s.push(k as u8 as char),
            k @ 0x60..=0x69 => s.push_str(&format!("Num {}", k - 0x60)),
            0x20 => s.push_str("Space"),
            0x2C => s.push_str("Print Screen"),
            0x13 => s.push_str("Pause"),
            0x91 => s.push_str("Scroll Lock"),
            0x2D => s.push_str("Insert"),
            0x24 => s.push_str("Home"),
            0x23 => s.push_str("End"),
            0x21 => s.push_str("Page Up"),
            0x22 => s.push_str("Page Down"),
            k => s.push_str(&format!("Key {k}")),
        }
        s
    }

    /// What was pressed, as a hotkey: a function key alone, others with Ctrl, Alt or Shift.
    pub fn from_press(key: egui::Key, m: egui::Modifiers) -> Option<Hotkey> {
        let name = key.name();
        let code = if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
            0x6F + n
        } else if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() {
            name.as_bytes()[0].to_ascii_uppercase() as u32
        } else {
            match key {
                egui::Key::Space => 0x20,
                egui::Key::Insert => 0x2D,
                egui::Key::Home => 0x24,
                egui::Key::End => 0x23,
                egui::Key::PageUp => 0x21,
                egui::Key::PageDown => 0x22,
                _ => return None,
            }
        };
        let mods = m.alt as u32 | (m.ctrl as u32) << 1 | (m.shift as u32) << 2;
        // A plain letter would no longer be typed anywhere.
        ((0x70..=0x87).contains(&code) || mods & 3 != 0).then_some(Hotkey { mods, key: code })
    }
}

/// The registered keys; let go of when dropped.
pub struct Hotkeys {
    keys: Vec<Hotkey>,
    thread: u32,
    running: Option<std::thread::JoinHandle<()>>,
    rx: mpsc::Receiver<usize>,
    /// Those another program has already.
    pub taken: Arc<Mutex<Vec<usize>>>,
}

impl Hotkeys {
    pub fn register(keys: &[Hotkey], wake: impl Fn() + Send + 'static) -> Hotkeys {
        let (tx, rx) = mpsc::channel();
        let (ready, up) = mpsc::channel();
        let taken = Arc::new(Mutex::new(Vec::new()));
        let (list, t) = (keys.to_vec(), taken.clone());
        let running = std::thread::spawn(move || unsafe {
            let mut msg: MSG = std::mem::zeroed();
            // Its queue has to be there before anyone posts to it.
            PeekMessageW(&mut msg, std::ptr::null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
            for (i, k) in list.iter().enumerate().filter(|(_, k)| k.key != 0) {
                if RegisterHotKey(std::ptr::null_mut(), i as i32 + 1, k.mods | MOD_NOREPEAT, k.key) == 0 {
                    t.lock().unwrap().push(i);
                }
            }
            let _ = ready.send(GetCurrentThreadId());
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY && msg.wParam >= 1 {
                    let _ = tx.send(msg.wParam - 1);
                    wake();
                }
            }
            for i in 0..list.len() {
                UnregisterHotKey(std::ptr::null_mut(), i as i32 + 1);
            }
        });
        Hotkeys { keys: keys.to_vec(), thread: up.recv().unwrap_or(0), running: Some(running), rx, taken }
    }

    pub fn is_for(&self, keys: &[Hotkey]) -> bool {
        self.keys == keys
    }

    /// The next key pressed: its place in the list.
    pub fn pressed(&self) -> Option<usize> {
        self.rx.try_recv().ok()
    }

    pub fn is_taken(&self, i: usize) -> bool {
        self.taken.lock().is_ok_and(|t| t.contains(&i))
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        // Waited for: the same keys may be registered again right away.
        if unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) } != 0
            && let Some(t) = self.running.take()
        {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_and_named() {
        let m = |ctrl, shift, alt| egui::Modifiers { ctrl, shift, alt, ..Default::default() };
        let k = Hotkey::from_press(egui::Key::F12, m(false, true, false)).unwrap();
        assert_eq!((k, k.label().as_str()), (Hotkey { mods: 4, key: 0x7B }, "Shift+F12"));
        assert_eq!(Hotkey::from_press(egui::Key::D, m(true, true, false)).unwrap().label(), "Ctrl+Shift+D");
        assert_eq!(Hotkey::from_press(egui::Key::D, m(false, true, false)), None);
        assert_eq!(Hotkey::from_press(egui::Key::Escape, m(true, false, false)), None);
        assert_eq!(Hotkey::default().label(), "None");
    }
}
