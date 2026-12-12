#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod formatters;
mod runtime;
mod store;
mod theme;
mod ui;
mod views;
mod windows;

#[cfg(all(test, feature = "test-support"))]
mod app_tests;

rust_i18n::i18n!("locales", fallback = "en");

fn main() {
    runtime::run();
}
