//! English text (the recorders' code asks for its text through these).

pub fn t(s: &str) -> &str {
    s
}

/// `{name}` replaced in `s`.
pub fn fmt(s: &str, args: &[(&str, &str)]) -> String {
    let mut out = s.to_string();
    for (k, v) in args {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}
