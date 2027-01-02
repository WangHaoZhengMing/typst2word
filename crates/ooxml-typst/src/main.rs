use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process;

use clap::{Parser, Subcommand};
use ooxml_typst::ast::{AstRoot, Document};
use ooxml_typst::{
    DslWriteOptions, XmlWriteOptions, format_dsl, parse_dsl, parse_openxml, write_dsl,
    write_openxml,
};

#[derive(Parser)]
#[command(
    name = "ooxml-typst",
    version,
    about = "Bidirectional Typst-like DSL <-> OpenXML (WordprocessingML) converter"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Resolve effective paragraph, run and table styles in a DOCX as JSON.
    Effective {
        input: PathBuf,
        /// document, header1, footer1, all-hf, footnotes, etc.
        #[arg(long, default_value = "document")]
        part: String,
        /// 1-based paragraph number in the part.
        #[arg(long)]
        paragraph: Option<usize>,
        /// 1-based table number in the part (including nested tables).
        #[arg(long)]
        table: Option<usize>,
        /// Paragraph style ID, e.g. Heading1.
        #[arg(long)]
        style: Option<String>,
    },
    /// Convert Typst-like DSL to OpenXML (word/document.xml or fragment)
    Dsl2xml {
        /// Input file (reads stdin if omitted or '-')
        input: Option<PathBuf>,
        /// Output file (writes stdout if omitted)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Emit compact single-line OpenXML
        #[arg(long)]
        compact: bool,
        /// Omit <?xml ...?> declaration
        #[arg(long)]
        no_decl: bool,
        /// Wrap fragment DSL blocks into <w:document><w:body>...</w:body></w:document>
        #[arg(long)]
        wrap_doc: bool,
    },
    /// Convert OpenXML to Typst-like DSL
    Xml2dsl {
        /// Input file (reads stdin if omitted or '-')
        input: Option<PathBuf>,
        /// Output file (writes stdout if omitted)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Disable syntactic sugar (strict explicit #p/#r form)
        #[arg(long)]
        no_sugar: bool,
        /// Emit hex colors ("FF0000") instead of named colors (red)
        #[arg(long)]
        hex_colors: bool,
    },
    /// Pretty-format a Typst-like DSL file
    Fmt {
        input: Option<PathBuf>,
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[arg(long)]
        no_sugar: bool,
        #[arg(long)]
        hex_colors: bool,
    },
    /// Dump the shared intermediate AST as JSON (auto-detects DSL or OpenXML input)
    Ast {
        input: Option<PathBuf>,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Validate DSL or OpenXML syntax (auto-detected)
    Check { input: Option<PathBuf> },
    /// Verify bidirectional lossless round-trip on input (DSL or OpenXML)
    Roundtrip {
        input: Option<PathBuf>,
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[arg(long)]
        compact: bool,
        #[arg(long)]
        no_sugar: bool,
        #[arg(long)]
        hex_colors: bool,
    },
}

fn main() {
    if let Err(msg) = run(Cli::parse()) {
        eprintln!("error: {}", msg);
        process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Command::Effective {
            input,
            part,
            paragraph,
            table,
            style,
        } => {
            use ooxml_typst::styles::{Selection, inspect_docx};
            if paragraph == Some(0) || table == Some(0) {
                return Err("paragraph and table indices start at 1".into());
            }
            let file = fs::File::open(&input).map_err(|e| format!("{}: {e}", input.display()))?;
            let select = Selection {
                paragraph,
                table,
                style: style.as_deref(),
            };
            let result = inspect_docx(file, &part, select)?;
            let mut out = std::io::BufWriter::new(io::stdout().lock());
            serde_json::to_writer(&mut out, &result).map_err(|e| e.to_string())?;
            writeln!(out)
                .and_then(|_| out.flush())
                .map_err(|e| e.to_string())
        }
        Command::Dsl2xml {
            input,
            output,
            compact,
            no_decl,
            wrap_doc,
        } => {
            let src = read_input(input.as_ref())?;
            let mut ast = parse_dsl(&src).map_err(|e| e.to_string())?;
            if wrap_doc && let AstRoot::Fragment(blocks) = ast {
                ast = AstRoot::Document(Document {
                    namespaces: Vec::new(),
                    extra_attrs: Vec::new(),
                    blocks,
                });
            }
            let xml = write_openxml(
                &ast,
                &XmlWriteOptions {
                    pretty: !compact,
                    xml_declaration: !no_decl,
                    ..Default::default()
                },
            );
            write_output(output.as_ref(), &xml)
        }
        Command::Xml2dsl {
            input,
            output,
            no_sugar,
            hex_colors,
        } => {
            let src = read_input(input.as_ref())?;
            let ast = parse_openxml(&src).map_err(|e| e.to_string())?;
            let dsl = write_dsl(
                &ast,
                &DslWriteOptions {
                    use_sugar: !no_sugar,
                    use_named_colors: !hex_colors,
                    ..Default::default()
                },
            );
            write_output(output.as_ref(), &dsl)
        }
        Command::Fmt {
            input,
            output,
            no_sugar,
            hex_colors,
        } => {
            let src = read_input(input.as_ref())?;
            let formatted = format_dsl(
                &src,
                &DslWriteOptions {
                    use_sugar: !no_sugar,
                    use_named_colors: !hex_colors,
                    ..Default::default()
                },
            )
            .map_err(|e| e.to_string())?;
            write_output(output.as_ref(), &formatted)
        }
        Command::Ast { input, output } => {
            let src = read_input(input.as_ref())?;
            let ast = if src.trim_start().starts_with('<') {
                parse_openxml(&src)
            } else {
                parse_dsl(&src)
            }
            .map_err(|e| e.to_string())?;
            let json = serde_json::to_string_pretty(&ast).map_err(|e| e.to_string())?;
            write_output(output.as_ref(), &json)
        }
        Command::Check { input } => {
            let src = read_input(input.as_ref())?;
            if src.trim_start().starts_with('<') {
                parse_openxml(&src).map_err(|e| e.to_string())?;
                println!("OK (valid OpenXML)");
            } else {
                parse_dsl(&src).map_err(|e| e.to_string())?;
                println!("OK (valid Typst-like OpenXML DSL)");
            }
            Ok(())
        }
        Command::Roundtrip {
            input,
            output,
            compact,
            no_sugar,
            hex_colors,
        } => {
            let src = read_input(input.as_ref())?;
            let xml_opts = XmlWriteOptions {
                pretty: !compact,
                ..Default::default()
            };
            let dsl_opts = DslWriteOptions {
                use_sugar: !no_sugar,
                use_named_colors: !hex_colors,
                ..Default::default()
            };

            let report = if src.trim_start().starts_with('<') {
                let ast1 = parse_openxml(&src).map_err(|e| e.to_string())?;
                let dsl = write_dsl(&ast1, &dsl_opts);
                let ast2 = parse_dsl(&dsl).map_err(|e| e.to_string())?;
                if ast1 != ast2 {
                    return Err("round-trip AST mismatch after XML -> DSL -> AST!".to_string());
                }
                let xml2 = write_openxml(&ast2, &xml_opts);
                let ratio = (1.0 - (dsl.len() as f64 / src.len().max(1) as f64)) * 100.0;
                format!(
                    "Round-trip OK! XML ({} bytes) <-> DSL ({} bytes, {:.1}% smaller)\n\n--- Generated DSL ---\n{}\n\n--- Re-emitted OpenXML ---\n{}",
                    src.len(),
                    dsl.len(),
                    ratio,
                    dsl,
                    xml2
                )
            } else {
                let ast1 = parse_dsl(&src).map_err(|e| e.to_string())?;
                let xml = write_openxml(&ast1, &xml_opts);
                let ast2 = parse_openxml(&xml).map_err(|e| e.to_string())?;
                let dsl2 = write_dsl(&ast2, &dsl_opts);
                let ast3 = parse_dsl(&dsl2).map_err(|e| e.to_string())?;
                let xml2 = write_openxml(&ast3, &xml_opts);
                if xml != xml2 {
                    return Err(
                        "round-trip XML mismatch after DSL -> XML -> DSL -> XML!".to_string()
                    );
                }
                format!(
                    "Round-trip OK! DSL ({} bytes) <-> XML ({} bytes)\n\n--- Generated OpenXML ---\n{}\n\n--- Re-emitted DSL ---\n{}",
                    src.len(),
                    xml.len(),
                    xml,
                    dsl2
                )
            };
            write_output(output.as_ref(), &report)
        }
    }
}

fn read_input(path: Option<&PathBuf>) -> Result<String, String> {
    match path {
        None => read_stdin(),
        Some(p) if p.as_os_str() == "-" => read_stdin(),
        Some(p) => {
            fs::read_to_string(p).map_err(|e| format!("failed to read '{}': {}", p.display(), e))
        }
    }
}

fn read_stdin() -> Result<String, String> {
    let mut buf = String::new();
    io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| format!("failed to read stdin: {}", e))?;
    Ok(buf)
}

fn write_output(path: Option<&PathBuf>, content: &str) -> Result<(), String> {
    match path {
        None => {
            let stdout = io::stdout();
            let mut handle = stdout.lock();
            writeln!(handle, "{}", content).map_err(|e| format!("failed to write stdout: {}", e))
        }
        Some(p) => fs::write(p, format!("{}\n", content))
            .map_err(|e| format!("failed to write '{}': {}", p.display(), e)),
    }
}
