mod app;
mod cache;
mod config;
mod s3_list;
mod scanner;

use crate::app::{AppState, DisplayData};
use anyhow::Result;
use clap::Parser;
use crossterm::event::{self, Event, KeyCode};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io::stdout;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

#[derive(Parser)]
#[command(name = "polarsquery", about = "Count rows in Hive-partitioned Parquet data on S3")]
struct Cli {
    bucket: String,

    #[arg(default_value = "")]
    prefix: String,

    #[arg(short, long, default_value = "./config.toml")]
    config: PathBuf,

    #[arg(short = 'i', long, default_value = "600")]
    interval: u64,

    #[arg(short = 'j', long, default_value = "64")]
    jobs: usize,

    #[arg(short, long, default_value = "us-east-1")]
    region: String,

    #[arg(long = "page-size", default_value = "200")]
    page_size: u32,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let cli = Cli::parse();

    let cfg = config::Config::from_file(&cli.config)?;

    let store = scanner::build_store(&cfg, &cli.bucket, &cli.region)?;
    let lister = scanner::build_lister(&cfg, &cli.bucket, &cli.region, cli.page_size)?;

    let state = Arc::new(RwLock::new(AppState::new(
        cli.bucket.clone(),
        cli.prefix.clone(),
    )));

    let scanner_state = Arc::clone(&state);
    let scanner_store = Arc::clone(&store);
    let scanner_bucket = cli.bucket.clone();
    let scanner_prefix = cli.prefix.clone();
    let scan_interval = Duration::from_secs(cli.interval);
    let scan_concurrency = cli.jobs;

    tokio::spawn(async move {
        scanner::scanner_loop(
            scanner_state,
            scanner_store,
            lister,
            scanner_bucket,
            scanner_prefix,
            scan_interval,
            scan_concurrency,
        )
        .await;
    });

    enable_raw_mode()?;
    let mut stdout = stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let tick_rate = Duration::from_millis(100);

    let result = run_loop(&mut terminal, &state, tick_rate).await;

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();

    result
}

async fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>,
    state: &Arc<RwLock<AppState>>,
    tick_rate: Duration,
) -> Result<()> {
    loop {
        let display = {
            let s = state.read().await;
            DisplayData::from_state(&s)
        };

        if terminal.draw(|f| app::render(f, &display)).is_err() {
            break;
        }

        if event::poll(tick_rate).unwrap_or(false)
            && matches!(event::read(), Ok(Event::Key(ev)) if ev.code == KeyCode::Char('q'))
        {
            break;
        }
    }
    Ok(())
}
