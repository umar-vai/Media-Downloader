//! Real recordings on this computer, checked with ffprobe: `cargo test --release live -- --ignored
//! --nocapture --test-threads 1`. The files go to %MD_LIVE% (or the temp folder).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::screen::{Region, Settings};
use super::session::{Files, Session, State, Target};
use super::sound::Sources;

fn dir() -> PathBuf {
    let d = std::env::var_os("MD_LIVE").map_or_else(std::env::temp_dir, PathBuf::from);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn probe(p: &std::path::Path) -> String {
    let o = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_name,width,height,avg_frame_rate,nb_frames,start_time,duration,color_space,color_range:format=duration,size", "-of", "compact"])
        .arg(p)
        .output();
    o.map(|o| String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)).unwrap_or_default()
}

fn wait(s: &Session, want: State) {
    let t = std::time::Instant::now();
    while s.state() != want {
        assert!(t.elapsed() < Duration::from_secs(12), "{:?}, not {want:?}", s.state());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn record(name: &str, target: Target, st: Settings, sound: bool, during: impl FnOnce(&Session)) -> PathBuf {
    let p = dir().join(format!("{name}.mp4"));
    let _ = std::fs::remove_file(&p);
    let sources = Arc::new(Sources::open(sound, None, None));
    std::thread::sleep(Duration::from_millis(400));
    let s = Session::start(target, Files { mp4: Some(p.clone()), ..Default::default() }, st, sources, None, || {});
    let t = std::time::Instant::now();
    wait(&s, State::Recording);
    println!("{name}: began after {:?} with {}", t.elapsed(), s.encoder());
    during(&s);
    s.stop();
    let t = std::time::Instant::now();
    wait(&s, State::Done);
    println!("{name}: {:?} recorded, saved in {:?}, {:?}", s.elapsed(), t.elapsed(), s.finished().unwrap());
    println!("{}", probe(&p));
    p
}

const AREA: Region = Region { x: 100, y: 100, w: 1280, h: 720 };

#[test]
#[ignore = "records this computer's screen"]
fn live_area_with_a_pause() {
    record("area", Target::Area(AREA), Settings::default(), true, |s| {
        std::thread::sleep(Duration::from_secs(2));
        s.pause();
        std::thread::sleep(Duration::from_secs(1));
        s.move_to(Region { x: 300, y: 200, ..AREA });
        s.resume();
        std::thread::sleep(Duration::from_secs(2));
    });
}

#[test]
#[ignore = "records this computer's screen"]
fn live_whole_screen_at_60() {
    let r = super::screen::monitors()[0].rect();
    for (name, st) in [
        ("full60", Settings { fps: 60, clicks: true, highlight: true, label: "Media Downloader".into(), ..Default::default() }),
        ("full60cpu", Settings { fps: 60, no_gpu: true, ..Default::default() }),
        ("hevc", Settings { hevc: true, ..Default::default() }),
        ("small720", Settings { height: 720, ..Default::default() }),
    ] {
        record(name, Target::Area(r), st, true, |_| std::thread::sleep(Duration::from_secs(4)));
    }
}

#[test]
#[ignore = "records this computer's screen"]
fn live_around_the_mouse_and_tiny() {
    record("mouse", Target::Mouse(640, 480), Settings::default(), false, |_| std::thread::sleep(Duration::from_secs(3)));
    record("tiny", Target::Area(Region { x: 10, y: 10, w: 64, h: 64 }), Settings::default(), true, |_| std::thread::sleep(Duration::from_secs(2)));
}

#[test]
#[ignore = "records this computer's sound"]
fn live_sound_only() {
    let d = dir();
    let files = Files { m4a: Some(d.join("s.m4a")), mp3: Some((d.join("s.mp3"), 192)), wav: Some(d.join("s.wav")), system_wav: Some(d.join("s-system.wav")), ..Default::default() };
    let sources = Arc::new(Sources::open(true, None, None));
    let s = Session::start(Target::Sound, files, Settings::default(), sources, None, || {});
    wait(&s, State::Recording);
    std::thread::sleep(Duration::from_secs(3));
    s.stop();
    wait(&s, State::Done);
    println!("{:?} recorded", s.elapsed());
    for f in s.finished().unwrap().unwrap() {
        println!("{} {}", f.display(), probe(&f));
    }
}

#[test]
#[ignore = "prints this computer's devices"]
fn live_devices() {
    println!("sound: {:?}", super::sound::devices());
    println!("webcams: {:?}", super::webcam::webcams());
    println!("encoders: {:?}", super::encode::hardware_encoders());
    println!("screens: {:?}", super::screen::monitors());
}

/// Two rounds, by hand: this one is killed in the middle, then `live_recover` mends the file.
#[test]
#[ignore = "records until it is killed"]
fn live_until_killed() {
    let p = dir().join("killed.mp4");
    let _ = std::fs::remove_file(&p);
    let sources = Arc::new(Sources::open(true, None, None));
    let s = Session::start(Target::Area(AREA), Files { mp4: Some(p.clone()), ..Default::default() }, Settings::default(), sources, None, || {});
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(500));
        println!("{:?} {}", s.elapsed(), p.metadata().map_or(0, |m| m.len()));
    }
}

#[test]
#[ignore = "after live_until_killed"]
fn live_recover() {
    for f in super::session::recover() {
        println!("{} {}", f.display(), probe(&f));
    }
}

#[test]
#[ignore = "records a window of this computer"]
fn live_window() {
    let all = super::pick::windows();
    println!("{:?}", all.iter().map(|w| (&w.title, w.rect)).collect::<Vec<_>>());
    let w = all.iter().find(|w| w.rect.w > 300 && w.rect.h > 200).expect("a window");
    record("window", Target::Window(w.hwnd), Settings::default(), false, |_| std::thread::sleep(Duration::from_secs(3)));
}

/// The recorder's windows on the screen, with MD_SHOW=1, as pictures.
#[test]
#[ignore = "shows windows on this computer's screen"]
fn live_look() {
    use super::frame::{Frame, Kind, Shown};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let on = super::shot::here();
    let area = Region { x: 500, y: 200, w: 900, h: 500 };
    let snap = |name: &str| {
        std::thread::sleep(Duration::from_millis(350));
        let c = super::shot::take(super::shot::What::Area(on), false).unwrap();
        super::shot::write(&c, &dir().join(format!("{name}.png")), 90).unwrap();
    };
    let all = || {
        let class = crate::win::wide("MediaDownloaderLayer");
        let mut v = Vec::new();
        let mut h = std::ptr::null_mut();
        loop {
            h = unsafe { FindWindowExW(std::ptr::null_mut(), h, class.as_ptr(), std::ptr::null()) };
            if h.is_null() {
                break v;
            }
            v.push(h as isize);
        }
    };
    let shown = |look| Shown {
        kind: Kind::Area,
        area,
        name: "Screen 1".into(),
        recent: vec![],
        session: None,
        sources: Some(Arc::new(Sources::open(true, None, None))),
        drawing: false,
        can_draw: true,
        hidden: false,
        count: None,
        key: "Record: F12".into(),
        look,
    };
    let f = Frame::show(shown(crate::ui::theme::LIGHT), || {});
    snap("frame-light");
    drop(f);
    let f = Frame::show(shown(crate::ui::theme::DARK), || {});
    std::thread::sleep(Duration::from_millis(200));
    // The pointer over REC, without moving the real one.
    for h in all() {
        unsafe { PostMessageW(h as _, WM_MOUSEMOVE, 0, (16 << 16) | 400) };
    }
    snap("frame-dark");
    f.change(|s| s.kind = Kind::Bar);
    f.change(|s| s.area = on);
    snap("bar");
    drop(f);
    let count = super::frame::Count::start(area, 3, || {});
    snap("count");
    drop(count);
    let d = super::draw::Drawing::start(on, crate::ui::theme::DARK, || {});
    std::thread::sleep(Duration::from_millis(300));
    let sheet = all().into_iter().find(|h| unsafe {
        let mut r = std::mem::zeroed();
        GetWindowRect(*h as _, &mut r);
        r.right - r.left == on.w
    });
    let at = |x: isize, y: isize| (y << 16) | x;
    if let Some(h) = sheet {
        unsafe {
            PostMessageW(h as _, WM_LBUTTONDOWN, 1, at(300, 300));
            for i in 0..60 {
                PostMessageW(h as _, WM_MOUSEMOVE, 1, at(300 + i * 8, 300 + ((i as f32 / 6.0).sin() * 60.0) as isize));
            }
            PostMessageW(h as _, WM_LBUTTONUP, 0, at(780, 300));
        }
    }
    snap("drawing");
    drop(d);
    let p = super::pick::Picker::start(super::pick::Want::Area, super::paint::Ink(0, 120, 212, 1.0), || {});
    snap("pick");
    drop(p);
    std::thread::sleep(Duration::from_millis(200));
    assert!(all().is_empty(), "windows are left on the screen");
}

/// Flashes and beeps shown by ffplay (MD_PLAY: the file) are recorded, to be measured after.
#[test]
#[ignore = "plays a clip on this computer"]
fn live_in_step() {
    let clip = std::env::var("MD_PLAY").expect("MD_PLAY");
    let mut play = std::process::Command::new("ffplay")
        .args(["-v", "error", "-noborder", "-alwaysontop", "-left", "300", "-top", "200", "-x", "1280", "-y", "720", "-autoexit"])
        .arg(clip)
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    record("step", Target::Area(Region { x: 300, y: 200, w: 1280, h: 720 }), Settings { fps: 60, ..Default::default() }, true, |s| {
        std::thread::sleep(Duration::from_secs(4));
        s.pause();
        std::thread::sleep(Duration::from_millis(1300));
        s.resume();
        std::thread::sleep(Duration::from_secs(5));
    });
    let _ = play.wait();
}

/// Two minutes of the whole screen: as many pictures and as much sound as there should be.
#[test]
#[ignore = "records this computer for two minutes"]
fn live_long() {
    record("long", Target::Area(Region { x: 0, y: 0, w: 1920, h: 1080 }), Settings { fps: 60, ..Default::default() }, true, |_| {
        std::thread::sleep(Duration::from_secs(120));
    });
}
