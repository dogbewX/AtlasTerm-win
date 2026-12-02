use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!(
            "atlas {} (AtlasTerm for Windows CLI)\n\n\
             Usage: atlas <group> <command> [options]\n\n\
             Pipe: {}\n\
             Data: {}\n\n\
             See docs/ARCHITECTURE.md for the full IPC/CLI roadmap.",
            atlasterm_core::VERSION,
            atlasterm_win::default_pipe_path(),
            atlasterm_win::data_dir().display()
        );
        return ExitCode::SUCCESS;
    }

    if matches!(args[0].as_str(), "-V" | "--version" | "version") {
        println!("atlas {}", atlasterm_core::VERSION);
        return ExitCode::SUCCESS;
    }

    eprintln!("AtlasTerm is not running (CLI IPC server implemented in Phase 5)");
    ExitCode::from(3)
}
