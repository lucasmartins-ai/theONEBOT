//! Language of the text the daemon shows to its owner: English by default,
//! pt-BR as an option.
//!
//! The daemon serves one owner, so the choice is one process-wide value. It is
//! loaded from the ledger at boot and changed through `PUT /api/v1/language`.
//! Text written for a model or a log stays in English and does not go through here.

use std::cell::Cell;
use std::fmt;
use std::str::FromStr;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::UnknownVariant;

literal_enum! {
    /// Same ids the dashboard uses (`dashboard/src/i18n/index.ts`).
    Lang {
        En => "en",
        Pt => "pt",
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::En as u8);

thread_local! {
    static SCOPED: Cell<Option<Lang>> = const { Cell::new(None) };
}

pub fn current() -> Lang {
    SCOPED.get().unwrap_or_else(|| {
        if CURRENT.load(Ordering::Relaxed) == Lang::Pt as u8 {
            Lang::Pt
        } else {
            Lang::En
        }
    })
}

pub fn set(lang: Lang) {
    if SCOPED.get().is_some() {
        SCOPED.set(Some(lang));
    } else {
        CURRENT.store(lang as u8, Ordering::Relaxed);
    }
}

/// Keeps the language, and any later [`set`], on this thread until dropped, so
/// tests running in parallel do not change each other's text.
#[must_use]
pub fn scoped(lang: Lang) -> ScopedLang {
    ScopedLang(SCOPED.replace(Some(lang)))
}

pub struct ScopedLang(Option<Lang>);

impl Drop for ScopedLang {
    fn drop(&mut self) {
        SCOPED.set(self.0);
    }
}

/// Fixed text in the current language.
pub fn pick(en: &'static str, pt: &'static str) -> &'static str {
    match current() {
        Lang::En => en,
        Lang::Pt => pt,
    }
}

/// `format!` with one template per language: ``tr!("Task `{id}` done.", "Tarefa `{id}` concluída.")``.
/// Both templates take the same arguments; use `{0}`, `{1}` when the order differs.
#[macro_export]
macro_rules! tr {
    ($en:literal, $pt:literal $(, $($arg:tt)*)?) => {
        match $crate::lang::current() {
            $crate::lang::Lang::En => format!($en $(, $($arg)*)?),
            $crate::lang::Lang::Pt => format!($pt $(, $($arg)*)?),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_is_the_default_and_a_scope_ends_with_its_guard() {
        let id = "tsk_1";
        assert_eq!(tr!("Task `{id}` done.", "Tarefa `{id}` concluída."), "Task `tsk_1` done.");
        {
            let _pt = scoped(Lang::Pt);
            assert_eq!(tr!("Task `{id}` done.", "Tarefa `{id}` concluída."), "Tarefa `tsk_1` concluída.");
            assert_eq!(tr!("{0} of {1}", "de {1}, {0}", 2, 5), "de 5, 2");
            set(Lang::En);
            assert_eq!(pick("yes", "sim"), "yes");
        }
        assert_eq!(current(), Lang::En);
    }
}
