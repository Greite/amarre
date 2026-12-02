use engine::worker::{Mode, run};
use uuid::Uuid;

fn mode() -> Option<Mode> {
    let mut args = std::env::args_os().skip(1);
    let flag = args.next()?;
    let id = Uuid::parse_str(args.next()?.to_str()?).ok()?;
    if args.next().is_some() {
        return None;
    }
    match flag.to_str()? {
        "--mount" => Some(Mode::Mount(id)),
        "--test" => Some(Mode::Test(id)),
        _ => None,
    }
}

#[tokio::main]
async fn main() {
    let Some(mode) = mode() else {
        eprintln!("Usage: amarre --mount <profile-id> | --test <profile-id>");
        std::process::exit(2);
    };
    // Tokio's stdin uses a blocking read that cannot be cancelled. Exit even if the
    // supervisor still holds the pipe open; run has already released the mounted volume.
    std::process::exit(run(mode).await);
}
