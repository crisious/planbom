//! Tiny two-language helper: every label is written as `t("한국어", "English")`.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(v: bool) {
    ENGLISH.store(v, Ordering::Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// Pick the label for the current language.
pub fn t(ko: &'static str, en: &'static str) -> &'static str {
    if is_english() {
        en
    } else {
        ko
    }
}
