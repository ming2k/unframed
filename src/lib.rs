//! unframed - Modern Wayland image viewer built with Rust and Optics.

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::cell::RefCell;
use std::env;
use std::io::{self, BufRead, IsTerminal, Read};
use std::path::Path;
use std::rc::Rc;

pub mod app;
pub mod binds;
pub mod commands;
pub mod config;
pub mod console;
pub mod image_loader;
pub mod ipc;
pub mod navigator;
mod pointer;
pub mod ppm;
pub mod svg;
pub mod viewport;

use app::App;
use config::{find_config_file, parse_hex_color, BackgroundMode, Config, TransparencyGrid};
use viewport::{ScalingMode, UpscalingMethod};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn print_help() {
    println!(
        r#"Usage: ufm [options] [paths...]
       unframed [options] [paths...]

A fast, lightweight image viewer for Wayland powered by optics.

Options:
  -h                         Show this help message and quit
  -v                         Show version and quit
  -b <background>            Set background color (6-digit hex or 'checks')
  -B <transparency>          Set image transparency grid (checks-light, checks-dark, white, black, off)
  -c <command>               Command to execute on launch (can be repeated)
  -C <command>               Command to execute on image change (can be repeated)
  -d                         Start with overlay visible
  -f                         Start fullscreen
  -i <id>                    Set Wayland application ID
  -l                         List remaining paths to stdout on exit
  -n <path|index>            Start with given path or index selected
  -r                         Load directories recursively
  -s <none|shrink|full|crop> Set initial scaling mode (default: full)
  -t <seconds>               Start in slideshow mode with given delay
  -u <linear|nearest_neighbour> Set upscaling method (default: linear)
  -w <title>                 Set window title
  -x                         Disable looping of input paths
  -V                         Enable verbose logging
  -W <width>                 Initial window width (default: 1280)
  -H <height>                Initial window height (default: 720)

Supported Formats:
  PNG, JPEG, GIF (animated), WebP (animated), BMP, TIFF, SVG (vector),
  PPM / PGM / PBM / PAM (ASCII and binary), QOI, Farbfeld, TGA, ICO, HDR.
"#
    );
}

pub fn run() {
    let args: Vec<String> = env::args().collect();

    let mut config = Config::default();

    // Load config file if found
    if let Some(cfg_path) = find_config_file() {
        let _ = config.load_from_file(&cfg_path);
    }

    let mut paths = Vec::new();
    let mut startup_commands = Vec::new();
    let mut on_image_change_commands = Vec::new();
    let mut app_id = "ai.opencode.unframed".to_string();
    let mut start_at_index_or_path: Option<String> = None;
    let mut verbose = false;
    let mut end_of_opts = false;

    let next_arg = |args: &[String], i: &mut usize, flag: &str| -> String {
        if *i + 1 >= args.len() {
            eprintln!("ufm: option '{flag}' requires an argument");
            std::process::exit(1);
        }
        *i += 1;
        args[*i].clone()
    };

    let mut i = 1;
    while i < args.len() {
        let arg = args[i].as_str();
        if end_of_opts {
            paths.push(args[i].clone());
            i += 1;
            continue;
        }
        match arg {
            "--" => end_of_opts = true,
            "-h" | "--help" => {
                print_help();
                return;
            }
            "-v" | "--version" => {
                println!("ufm (unframed) version {VERSION}");
                return;
            }
            "-b" => {
                let val = next_arg(&args, &mut i, "-b");
                if val.eq_ignore_ascii_case("checks") {
                    config.background = BackgroundMode::Checks;
                } else if let Some(c) = parse_hex_color(&val, 255) {
                    config.background = BackgroundMode::Solid(c);
                } else {
                    eprintln!(
                        "ufm: invalid background color '{val}' (expected 6-digit hex or 'checks')"
                    );
                    std::process::exit(1);
                }
            }
            "-B" | "--transparency" => {
                let val = next_arg(&args, &mut i, arg);
                if let Some(mode) = TransparencyGrid::parse(&val) {
                    config.transparency_grid = mode;
                } else {
                    eprintln!("ufm: invalid transparency mode '{val}'");
                    std::process::exit(1);
                }
            }
            "-c" => startup_commands.push(next_arg(&args, &mut i, "-c")),
            "-C" => on_image_change_commands.push(next_arg(&args, &mut i, "-C")),
            "-d" => config.overlay_enabled = true,
            "-f" => config.fullscreen = true,
            "-i" => app_id = next_arg(&args, &mut i, "-i"),
            "-l" => config.list_files_at_exit = true,
            "-n" => start_at_index_or_path = Some(next_arg(&args, &mut i, "-n")),
            "-r" => config.recursive_load = true,
            "-s" => {
                let val = next_arg(&args, &mut i, "-s");
                if let Some(mode) = ScalingMode::parse(&val) {
                    config.scaling_mode = mode;
                } else {
                    eprintln!(
                        "ufm: invalid scaling mode '{val}' (expected none, shrink, full, or crop)"
                    );
                    std::process::exit(1);
                }
            }
            "-t" => {
                let val = next_arg(&args, &mut i, "-t");
                match val.parse::<f64>() {
                    Ok(d) if d.is_finite() && d >= 0.0 => config.slideshow_duration = d,
                    _ => {
                        eprintln!("ufm: invalid slideshow duration '{val}' (expected non-negative number)");
                        std::process::exit(1);
                    }
                }
            }
            "-u" => {
                let val = next_arg(&args, &mut i, "-u");
                if let Some(m) = UpscalingMethod::parse(&val) {
                    config.upscaling_method = m;
                } else {
                    eprintln!("ufm: invalid upscaling method '{val}' (expected linear or nearest_neighbour)");
                    std::process::exit(1);
                }
            }
            "-w" => config.title_text = next_arg(&args, &mut i, "-w"),
            "-x" => config.loop_input = false,
            "-V" => verbose = true,
            "-W" => {
                let val = next_arg(&args, &mut i, "-W");
                match val.parse::<i32>() {
                    Ok(w) if w > 0 => config.width = w,
                    _ => {
                        eprintln!("ufm: invalid window width '{val}' (expected positive integer)");
                        std::process::exit(1);
                    }
                }
            }
            "-H" => {
                let val = next_arg(&args, &mut i, "-H");
                match val.parse::<i32>() {
                    Ok(h) if h > 0 => config.height = h,
                    _ => {
                        eprintln!("ufm: invalid window height '{val}' (expected positive integer)");
                        std::process::exit(1);
                    }
                }
            }
            "-" => paths.push("-".to_string()),
            other if other.starts_with('-') => {
                eprintln!(
                    "ufm: unknown option '{other}' (use -- to pass filenames starting with '-')"
                );
                std::process::exit(1);
            }
            _ => paths.push(args[i].clone()),
        }
        i += 1;
    }

    if verbose {
        eprintln!(
            "ufm {VERSION}: {} input path(s), window {}x{}, scaling={}",
            paths.len(),
            config.width,
            config.height,
            config.scaling_mode.as_str()
        );
    }

    // Check Wayland-only requirement (after CLI parsing so --help / --version work headless)
    if env::var("WAYLAND_DISPLAY").is_err() && env::var("WAYLAND_SOCKET").is_err() {
        eprintln!(
            "ufm: Wayland connection required (WAYLAND_DISPLAY is not set). X11 is not supported."
        );
        std::process::exit(1);
    }

    // Handle stdin
    let stdin_is_piped = !io::stdin().is_terminal();
    let mut stdin_data = None;

    if paths.iter().any(|p| p == "-") {
        let mut buf = Vec::new();
        if let Err(e) = io::stdin().read_to_end(&mut buf) {
            eprintln!("Failed to read stdin: {e}");
        } else {
            stdin_data = Some(buf);
        }
    } else if paths.is_empty() && stdin_is_piped {
        let stdin = io::stdin();
        for line in stdin.lock().lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if !trimmed.is_empty() && Path::new(trimmed).exists() {
                paths.push(trimmed.to_string());
            }
        }
    }

    let app = Rc::new(RefCell::new(App::new(
        config.clone(),
        paths,
        stdin_data,
        startup_commands,
        on_image_change_commands,
    )));

    // Handle start_at_index_or_path if provided
    if let Some(start_target) = start_at_index_or_path {
        let mut app_mut = app.borrow_mut();
        if let Ok(idx) = start_target.parse::<isize>() {
            app_mut.navigator.select_abs(idx);
        } else if let Some(pos) = app_mut.navigator.find_path(&start_target) {
            app_mut.navigator.select_abs((pos + 1) as isize);
        }
        app_mut.reload_current_image();
    }

    let initial_title = app.borrow().format_overlay_text(&config.title_text);

    // Initial window configuration
    let app_cfg = match optics_app::Config::new(&initial_title).and_then(|cfg| cfg.app_id(&app_id))
    {
        Ok(cfg) => cfg
            .size(config.width, config.height)
            .devtools(optics_app::DevtoolsMode::Env),
        Err(e) => {
            eprintln!("ufm: invalid window configuration: {e}");
            std::process::exit(1);
        }
    };

    let app_event = Rc::clone(&app);
    let app_start = Rc::clone(&app);
    let app_stop = Rc::clone(&app);
    let app_build = Rc::clone(&app);
    let app_record = Rc::clone(&app);

    let result = optics_app::Application::builder(app_cfg)
        .on_event(move |event| {
            // SAFETY: Optics delivers the active payload for this event tag.
            unsafe { app_event.borrow_mut().on_event(event) }
        })
        .on_start(move |host| app_start.borrow_mut().on_start(&host))
        .on_stop(move |host| app_stop.borrow_mut().on_stop(&host))
        .on_record(move |mut host| app_record.borrow_mut().on_record(&mut host))
        .run(move |frame, input| {
            app_build.borrow_mut().on_build(frame, input);
        });

    if let Err(e) = result {
        eprintln!("Application error: {e}");
        std::process::exit(1);
    }
}
