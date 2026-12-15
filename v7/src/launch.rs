//! Open a file, a folder or an address with its program.

pub fn open(target: impl AsRef<std::ffi::OsStr>) {
    let p = std::path::PathBuf::from(target.as_ref());
    std::thread::spawn(move || {
        #[cfg(windows)]
        {
            crate::win::open(&p);
        }
    });
}
