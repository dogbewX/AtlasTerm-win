use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

use atlasterm_core::api::cli::ProcessEnv;
use atlasterm_core::api::offline::NOT_RUNNING_MESSAGE;
use atlasterm_core::api::{
    run_offline, ApiRequest, ApiResponse, CliCommand, CliOutputFormatter, CliParser, RequestId,
};
use atlasterm_core::integrations::is_valid_session_ref;
use atlasterm_win::pipe_client::{PipeClient, PipeClientError};

mod hook;
mod integration;

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().skip(1).collect();

    // Hook mode runs before any parser, pipe or SQLite work and is always silent.
    if hook::is_hook_invocation(&args) {
        hook::run(&args);
        return ExitCode::SUCCESS;
    }

    if args.first().is_some_and(|a| a == "integration") {
        let rest = &args[1..];
        if rest.iter().any(|a| a == "--help" || a == "-h") {
            println!("{}", atlasterm_core::integrations::cli::USAGE);
            return ExitCode::SUCCESS;
        }
        return ExitCode::from(integration::run(rest));
    }

    if args.len() >= 2 && args[0] == "pane" && args[1] == "report-agent-session" {
        strip_hook_marker(&mut args);
    }

    if args.len() == 1 && matches!(args[0].as_str(), "-V" | "--version" | "version") {
        println!("atlas {}", atlasterm_core::VERSION);
        return ExitCode::SUCCESS;
    }

    let command = match CliParser::parse(&args, &ProcessEnv) {
        Ok(cmd) => cmd,
        Err(err) if err.is_help => {
            println!("{}", err.message);
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprintln!("{}", err.message);
            return ExitCode::from(2);
        }
    };

    if command.method == "pane.report_agent_session" {
        let session = command.params.get("session").and_then(|v| v.as_str());
        if !session.is_some_and(is_valid_session_ref) {
            eprintln!("Invalid session id for 'pane report-agent-session'");
            return ExitCode::from(2);
        }
    }

    let pipe_path = atlasterm_win::default_pipe_path();
    let mut client = match PipeClient::connect(&pipe_path) {
        Ok(client) => client,
        Err(PipeClientError::NotRunning(_)) => return run_offline_cli(&command),
        Err(PipeClientError::Io(msg)) => {
            eprintln!("error: io_error: {msg}");
            return ExitCode::from(1);
        }
    };

    let request = ApiRequest {
        id: RequestId::Int(1),
        method: command.method.clone(),
        params: command.params.clone(),
    };

    if command.is_subscription {
        let mut stdout = io::stdout().lock();
        match client.stream_events(&request, |line| {
            let _ = writeln!(stdout, "{line}");
            let _ = stdout.flush();
        }) {
            Ok(resp) if resp.ok => ExitCode::SUCCESS,
            Ok(resp) => {
                print_api_error(&resp);
                ExitCode::from(1)
            }
            Err(PipeClientError::NotRunning(_)) => {
                eprintln!("{NOT_RUNNING_MESSAGE}");
                ExitCode::from(3)
            }
            Err(PipeClientError::Io(msg)) => {
                eprintln!("error: io_error: {msg}");
                ExitCode::from(1)
            }
        }
    } else {
        match client.send_request(&request) {
            Ok(resp) if resp.ok => {
                let output = CliOutputFormatter::format(&resp, &command);
                if !output.is_empty() {
                    println!("{output}");
                }
                ExitCode::SUCCESS
            }
            Ok(resp) => {
                print_api_error(&resp);
                ExitCode::from(1)
            }
            Err(PipeClientError::NotRunning(_)) => run_offline_cli(&command),
            Err(PipeClientError::Io(msg)) => {
                eprintln!("error: io_error: {msg}");
                ExitCode::from(1)
            }
        }
    }
}

fn run_offline_cli(command: &CliCommand) -> ExitCode {
    let dir = atlasterm_win::data_dir();
    let db_path = dir.join("sessions.db");
    let session_json_path = dir.join("session.json");
    let (code, output) = run_offline(command, &db_path, &session_json_path);
    if !output.is_empty() {
        if code == 0 {
            println!("{output}");
        } else {
            eprintln!("{output}");
        }
    }
    ExitCode::from(code.clamp(0, 255) as u8)
}

fn print_api_error(resp: &ApiResponse) {
    if let Some(err) = &resp.error {
        eprintln!("{}", CliOutputFormatter::format_error(err));
    } else {
        eprintln!("error: unknown: An error occurred");
    }
}

/// Drops `--hook-marker <value>` / `--hook-marker=<value>`; the marker only tags hook commands.
fn strip_hook_marker(args: &mut Vec<String>) {
    let mut out = Vec::with_capacity(args.len());
    let mut iter = args.drain(..);
    while let Some(arg) = iter.next() {
        if arg == "--hook-marker" {
            iter.next();
        } else if !arg.starts_with("--hook-marker=") {
            out.push(arg);
        }
    }
    drop(iter);
    *args = out;
}
