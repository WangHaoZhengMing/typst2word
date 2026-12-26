//! CLI entrypoint for `word2typst`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use word2typst::{ConvertOptions, convert_docx_path};

fn print_usage() {
    eprintln!(
        "\
word2typst — LLM-assisted Word (.docx) to Typst converter

USAGE:
  word2typst <input.docx> [OPTIONS]

OPTIONS:
  -o, --out <dir>      Output bundle directory (default: <input_stem>_typst)
  --stdout-typ         Print draft.typ directly to stdout (does not write files)
  --stdout-context     Print context.md directly to stdout (does not write files)
  --stdout-json        Print style_spec.json directly to stdout (does not write files)
  --no-assets          Skip extracting media files into assets/
  --no-context         Skip writing context.md
  --no-json            Skip writing style_spec.json
  -h, --help           Show this help message"
    );
}

enum StdoutMode {
    None,
    Typ,
    Context,
    Json,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return if args.is_empty() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }

    let mut input_path: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut opts = ConvertOptions::default();
    let mut stdout_mode = StdoutMode::None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("error: missing value for -o/--out");
                    return ExitCode::FAILURE;
                }
                out_dir = Some(PathBuf::from(&args[i]));
            }
            "--stdout-typ" => stdout_mode = StdoutMode::Typ,
            "--stdout-context" => stdout_mode = StdoutMode::Context,
            "--stdout-json" => stdout_mode = StdoutMode::Json,
            "--no-assets" => opts.write_assets = false,
            "--no-context" => opts.write_context = false,
            "--no-json" => opts.write_json = false,
            arg if arg.starts_with('-') => {
                eprintln!("error: unknown option '{arg}'");
                print_usage();
                return ExitCode::FAILURE;
            }
            arg => {
                if input_path.is_some() {
                    eprintln!("error: multiple input files specified ('{arg}')");
                    return ExitCode::FAILURE;
                }
                input_path = Some(PathBuf::from(arg));
            }
        }
        i += 1;
    }

    let Some(input) = input_path else {
        eprintln!("error: missing <input.docx>");
        print_usage();
        return ExitCode::FAILURE;
    };

    let bundle = match convert_docx_path(&input) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };

    match stdout_mode {
        StdoutMode::Typ => {
            print!("{}", bundle.draft_typ);
            return ExitCode::SUCCESS;
        }
        StdoutMode::Context => {
            print!("{}", bundle.context_md);
            return ExitCode::SUCCESS;
        }
        StdoutMode::Json => {
            print!("{}", bundle.style_spec_json);
            return ExitCode::SUCCESS;
        }
        StdoutMode::None => {}
    }

    let target_dir = out_dir.unwrap_or_else(|| default_out_dir(&input));
    if let Err(e) = bundle.write_to_dir(&target_dir, &opts) {
        eprintln!("error: {e}");
        return ExitCode::FAILURE;
    }

    let st = &bundle.document.design_system.stats;
    println!("Converted '{}' -> '{}'", input.display(), target_dir.display());
    println!(
        "  draft.typ | sections={} headings={} paragraphs={} lists={} tables={} equations={} images={} todos={}",
        bundle.document.sections.len(),
        st.headings,
        st.paragraphs,
        st.list_items,
        st.tables,
        st.equations,
        st.images,
        st.fallbacks,
    );
    if opts.write_context {
        println!("  context.md | {} hints, {} pseudo-heading patterns, {} comments",
            bundle.document.hints.len(),
            bundle.document.design_system.pseudo_headings.len(),
            bundle.document.comments.len(),
        );
    }
    if opts.write_json {
        println!("  style_spec.json | full machine-readable IR");
    }
    if opts.write_assets && !bundle.document.assets.is_empty() {
        println!("  assets/ | {} extracted media files", bundle.document.assets.len());
    }

    ExitCode::SUCCESS
}

fn default_out_dir(input: &Path) -> PathBuf {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let parent = input.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!("{stem}_typst"))
}
