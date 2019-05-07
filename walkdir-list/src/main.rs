use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Args, Parser, Subcommand, ValueEnum};
use grep_cli::StandardStream;
use termcolor::ColorChoice;
use walkdir::{
    DirEntry, WalkDir,
    cursor::{Cursor, CursorEntry},
};

#[derive(Parser)]
#[command(about, version)]
struct Cli {
    /// Print only the number of entries that would be listed.
    #[arg(long, global = true)]
    count: bool,
    /// Print the entry count and total metadata length in bytes.
    ///
    /// The two totals are separated by a tab. Implies --count.
    #[arg(long, global = true)]
    file_size: bool,
    /// Buffering mode for standard output.
    #[arg(long, global = true, value_enum, default_value_t = Buffering::Auto)]
    buffering: Buffering,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum Buffering {
    /// Use line buffering on a terminal and block buffering otherwise.
    Auto,
    Line,
    Block,
}

impl Buffering {
    fn stdout(self) -> StandardStream {
        match self {
            Buffering::Auto => grep_cli::stdout(ColorChoice::Never),
            Buffering::Line => {
                grep_cli::stdout_buffered_line(ColorChoice::Never)
            }
            Buffering::Block => {
                grep_cli::stdout_buffered_block(ColorChoice::Never)
            }
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// List a path and its descendants.
    Recursive(Recursive),
    /// List the immediate children of a directory.
    Shallow(Shallow),
}

#[derive(Args)]
struct Recursive {
    /// Traversal backend to use.
    #[arg(long, value_enum, default_value_t = RecursiveBackend::WalkDir3)]
    backend: RecursiveBackend,
    /// Follow symbolic links.
    #[arg(long)]
    follow_links: bool,
    /// Visit directories after their contents.
    #[arg(long)]
    contents_first: bool,
    /// Yield mount points without descending into other filesystems.
    #[arg(long)]
    same_file_system: bool,
    /// Minimum depth to print, with the root at depth zero.
    #[arg(long, default_value_t = 0)]
    min_depth: usize,
    /// Maximum depth to visit. Omit for no effective limit.
    #[arg(long)]
    max_depth: Option<usize>,
    /// Maximum number of open descriptors. Omit for no effective limit.
    #[arg(long)]
    max_open: Option<usize>,
    /// Path to start from.
    #[arg(default_value = ".")]
    path: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
enum RecursiveBackend {
    #[value(name = "walkdir3")]
    WalkDir3,
    /// Use the published walkdir 2.x crate.
    #[value(name = "walkdir2")]
    WalkDir2,
    Cursor,
}

#[derive(Args)]
struct Shallow {
    /// Directory listing backend to use.
    #[arg(long, value_enum, default_value_t = ShallowBackend::Cursor)]
    backend: ShallowBackend,
    /// Directory to list.
    #[arg(default_value = ".")]
    path: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
enum ShallowBackend {
    Cursor,
    Std,
    /// Use the published walkdir 2.x crate.
    #[value(name = "walkdir2")]
    WalkDir2,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mode = if cli.file_size {
        OutputMode::FileSize { count: 0, bytes: 0 }
    } else if cli.count {
        OutputMode::Count(0)
    } else {
        OutputMode::Paths
    };
    let mut out =
        Output { stdout: cli.buffering.stdout(), mode, failed: false };
    let result = match cli.command {
        Command::Recursive(args) => list_recursive(args, &mut out),
        Command::Shallow(args) => list_shallow(args, &mut out),
    };
    if let Err(err) = result.and_then(|()| out.finish()) {
        if err.kind() != io::ErrorKind::BrokenPipe {
            out.error(None, &err.into());
        }
    }
    ExitCode::from(u8::from(out.failed))
}

fn list_recursive(args: Recursive, out: &mut Output) -> io::Result<()> {
    let max_depth = args.max_depth.unwrap_or(usize::MAX);
    let max_open = args.max_open.unwrap_or(usize::MAX);
    match args.backend {
        RecursiveBackend::WalkDir3 => {
            let walk = WalkDir::new(args.path)
                .follow_links(args.follow_links)
                .contents_first(args.contents_first)
                .same_file_system(args.same_file_system)
                .min_depth(args.min_depth)
                .max_depth(max_depth)
                .max_open(max_open);
            for result in walk {
                let result = result.map_err(anyhow::Error::from);
                out.entry(result.as_ref(), None, DirEntry::path, |entry| {
                    entry
                        .metadata()
                        .map(|md| md.len())
                        .map_err(|err| (None, err))
                })?;
            }
            Ok(())
        }
        RecursiveBackend::WalkDir2 => {
            let walk = walkdir2::WalkDir::new(args.path)
                .follow_links(args.follow_links)
                .contents_first(args.contents_first)
                .same_file_system(args.same_file_system)
                .min_depth(args.min_depth)
                .max_depth(max_depth)
                .max_open(max_open);
            list_walkdir2(walk, out)
        }
        RecursiveBackend::Cursor => {
            let cursor = Cursor::builder()
                .follow_links(args.follow_links)
                .contents_first(args.contents_first)
                .same_file_system(args.same_file_system)
                .min_depth(args.min_depth)
                .max_depth(max_depth)
                .max_open(max_open)
                .build(args.path);
            list_cursor(cursor, out)
        }
    }
}

fn list_shallow(args: Shallow, out: &mut Output) -> io::Result<()> {
    match args.backend {
        ShallowBackend::Cursor => {
            let cursor =
                Cursor::builder().min_depth(1).max_depth(1).build(args.path);
            list_cursor(cursor, out)
        }
        ShallowBackend::Std => {
            match fs::read_dir(&args.path) {
                Ok(entries) => {
                    for result in entries {
                        let result = result.map_err(anyhow::Error::from);
                        out.entry(
                            result.as_ref(),
                            Some(&args.path),
                            fs::DirEntry::path,
                            |entry| {
                                entry
                                    .metadata()
                                    .map(|md| md.len())
                                    .map_err(|err| (Some(entry.path()), err))
                            },
                        )?;
                    }
                }
                Err(err) => out.error(Some(&args.path), &err.into()),
            }
            Ok(())
        }
        ShallowBackend::WalkDir2 => {
            let walk =
                walkdir2::WalkDir::new(args.path).min_depth(1).max_depth(1);
            list_walkdir2(walk, out)
        }
    }
}

fn list_walkdir2(walk: walkdir2::WalkDir, out: &mut Output) -> io::Result<()> {
    for result in walk {
        let result = result.map_err(anyhow::Error::from);
        out.entry(result.as_ref(), None, walkdir2::DirEntry::path, |entry| {
            entry.metadata().map(|md| md.len()).map_err(|err| (None, err))
        })?;
    }
    Ok(())
}

fn list_cursor(mut cursor: Cursor, out: &mut Output) -> io::Result<()> {
    while let Some(result) = cursor.next() {
        let result = result.map_err(anyhow::Error::from);
        out.entry(
            result.as_ref(),
            None,
            |entry| entry.dir_entry().path(),
            |entry| {
                cursor_entry_size(entry)
                    .map_err(|err| (Some(entry.dir_entry().path()), err))
            },
        )?;
    }
    Ok(())
}

fn cursor_entry_size(entry: &CursorEntry<'_>) -> io::Result<u64> {
    let dent = entry.dir_entry();
    let followed = dent.path_is_symlink() && !dent.file_type().is_symlink();
    let metadata = match (entry.parent(), followed) {
        (Some(parent), true) => parent.metadata(dent.file_name()),
        (Some(parent), false) => parent.symlink_metadata(dent.file_name()),
        (None, true) => walkdir::metadata(dent.path()),
        (None, false) => walkdir::symlink_metadata(dent.path()),
    }?;
    Ok(metadata.len())
}

struct Output {
    stdout: StandardStream,
    mode: OutputMode,
    failed: bool,
}

enum OutputMode {
    Paths,
    Count(u64),
    FileSize { count: u64, bytes: u128 },
}

impl Output {
    fn entry<T, P: AsRef<Path>, E: Into<anyhow::Error>>(
        &mut self,
        result: Result<T, &anyhow::Error>,
        error_path: Option<&Path>,
        path: impl FnOnce(T) -> P,
        size: impl FnOnce(T) -> Result<u64, (Option<P>, E)>,
    ) -> io::Result<()> {
        match result {
            Ok(entry) => match &mut self.mode {
                OutputMode::Paths => self.path(path(entry).as_ref()),
                OutputMode::Count(count) => {
                    *count += 1;
                    Ok(())
                }
                OutputMode::FileSize { count, bytes } => {
                    *count += 1;
                    match size(entry) {
                        Ok(len) => *bytes += u128::from(len),
                        Err((path, err)) => {
                            self.error(
                                path.as_ref().map(AsRef::as_ref),
                                &err.into(),
                            );
                        }
                    }
                    Ok(())
                }
            },
            Err(err) => {
                self.error(error_path, err);
                Ok(())
            }
        }
    }

    fn finish(&mut self) -> io::Result<()> {
        match self.mode {
            OutputMode::Paths => {}
            OutputMode::Count(count) => writeln!(self.stdout, "{count}")?,
            OutputMode::FileSize { count, bytes } => {
                writeln!(self.stdout, "{count}\t{bytes}")?;
            }
        }
        self.stdout.flush()
    }

    fn path(&mut self, path: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;

            self.stdout.write_all(path.as_os_str().as_bytes())?;
            self.stdout.write_all(b"\n")
        }
        #[cfg(not(unix))]
        writeln!(self.stdout, "{}", path.display())
    }

    fn error(&mut self, path: Option<&Path>, err: &anyhow::Error) {
        self.failed = true;
        let mut stderr = io::stderr().lock();
        let message = match path {
            Some(path) => format!("walkdir-list: {}: {err:#}", path.display()),
            None => format!("walkdir-list: {err:#}"),
        };
        let message = message.replace('\r', "\\r").replace('\n', "\\n");
        let _ = writeln!(stderr, "{message}");
    }
}
