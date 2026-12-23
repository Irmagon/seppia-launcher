mod aria;
mod config;
mod engine;
mod gpu;
mod launch;
mod menu;
mod models;

use std::io::Write;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetConsoleOutputCP(cp: u32) -> i32;
    fn SetConsoleCP(cp: u32) -> i32;
}

fn main() {
    unsafe {
        SetConsoleOutputCP(65001);
        SetConsoleCP(65001);
    }
    let code = menu::run();
    std::io::stdout().flush().ok();
    std::process::exit(code);
}
