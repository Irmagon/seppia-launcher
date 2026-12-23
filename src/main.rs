#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod aria;
mod config;
mod engine;
mod gpu;
mod gui;
mod hf;
mod launch;
mod menu;
mod models;
mod settings;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetConsoleOutputCP(cp: u32) -> i32;
    fn SetConsoleCP(cp: u32) -> i32;
}

fn main() {
    // отладка/проверка: seppia-launcher --hf-list <repo>
    let argv: Vec<String> = std::env::args().collect();
    if argv.len() == 3 && argv[1] == "--hf-list" {
        match hf::list_files(&argv[2]) {
            Ok(list) => {
                for (p, s) in &list {
                    println!("{s}\t{p}");
                }
                println!("-- {} файлов", list.len());
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if argv.iter().any(|a| a == "--cli") {
        unsafe {
            SetConsoleOutputCP(65001);
            SetConsoleCP(65001);
        }
        std::process::exit(menu::run());
    }
    if let Err(e) = gui::run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
