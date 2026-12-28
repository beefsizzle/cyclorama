#[cfg(feature = "tui")]
use std::io::IsTerminal;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};

use cyclorama::demo::generate_demo_scene;
use cyclorama::render::DirtyRenderer;
use cyclorama::scene::{ScaleMode, Scene};
#[cfg(feature = "wayland")]
use cyclorama::{
    control::{self, Answer, Request},
    Overrides, Wallpaper,
};

#[cfg(feature = "tui")]
mod tui;

/// Like `println!`, but goes on when nobody reads the rest, as in `cyclorama info x.png | head -1`.
macro_rules! say {
    ($($text:tt)*) => {
        match writeln!(io::stdout(), $($text)*) {
            Err(e) if e.kind() != io::ErrorKind::BrokenPipe => panic!("can't print: {e}"),
            _ => {}
        }
    };
}

/// Without a command, `cyclorama` opens a list of your wallpapers.
#[derive(Parser, Debug)]
#[command(
    name = "cyclorama",
    version,
    about = "Ultra-lightweight Wayland color-cycling animated wallpaper engine"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run a scene (indexed PNG+TOML, Deluxe Paint .lbm/.iff, or CanvasCycle .json) on Wayland.
    ///
    /// If a wallpaper is already running, it switches to the new one. With `--output` it always starts
    /// a wallpaper of its own, which isn't remembered.
    Run {
        /// Path to the scene file (.png, .lbm, .bbm, .iff, or .json). Leave it out to use the last one.
        image: Option<PathBuf>,
        /// Optional path to a TOML sidecar override (defaults to `<image>.toml` if present).
        #[arg(short, long)]
        config: Option<PathBuf>,
        /// Only attach to a specific Wayland output (e.g. DP-1, eDP-1).
        #[arg(short, long)]
        output: Option<String>,
        /// Override scaling mode.
        #[arg(short, long, value_enum)]
        scale: Option<CliScaleMode>,
        /// Override crisp integer pre-scaling (true/false).
        #[arg(long)]
        crisp: Option<bool>,
        /// Override frame rate cap (Hz).
        #[arg(long)]
        fps: Option<u32>,
        /// Override smooth blend-shifting (true/false).
        #[arg(long)]
        blend: Option<bool>,
        /// Leave the terminal it was started from.
        #[cfg(feature = "tui")]
        #[arg(long, hide = true)]
        background: bool,
    },

    /// Generate (and optionally run) the built-in procedural demo scene.
    Demo {
        /// Save the demo scene to `<stem>.png` and `<stem>.toml`.
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Export an animated preview GIF.
        #[cfg(feature = "bake")]
        #[arg(long)]
        preview: Option<PathBuf>,
        /// Run immediately on Wayland (default when neither --out nor --preview is given).
        #[arg(long)]
        run: bool,
        /// Only attach to a specific Wayland output when running.
        #[arg(short = 'O', long)]
        output: Option<String>,
    },

    /// Bake a normal wallpaper + LLM-generated recipe.toml into an animated indexed PNG + TOML scene.
    #[cfg(feature = "bake")]
    Bake {
        /// Source wallpaper image (PNG, JPEG, WebP).
        input: PathBuf,
        /// Declarative recipe TOML describing zones, flows, and palettes.
        recipe: PathBuf,
        /// Output stem (writes `<out>.png` and `<out>.toml`).
        #[arg(short, long)]
        out: PathBuf,
        /// Optional animated preview GIF path.
        #[arg(long)]
        preview: Option<PathBuf>,
        /// Preview GIF duration in seconds.
        #[arg(long, default_value_t = 3.0)]
        preview_secs: f32,
    },

    /// Overlay a labeled 0.0–1.0 coordinate grid on a wallpaper to help an LLM write recipe.toml.
    #[cfg(feature = "bake")]
    Grid {
        /// Source wallpaper image.
        input: PathBuf,
        /// Output image path (defaults to `<stem>_grid.png`).
        #[arg(short, long)]
        out: Option<PathBuf>,
    },

    /// Convert a classic Deluxe Paint (.lbm/.iff) or CanvasCycle (.json) scene into indexed PNG + TOML.
    Convert {
        /// Source retro scene (.lbm, .bbm, .iff, .json).
        input: PathBuf,
        /// Output stem (writes `<out>.png` and `<out>.toml`).
        #[arg(short, long)]
        out: PathBuf,
        /// Optional animated preview GIF path.
        #[cfg(feature = "bake")]
        #[arg(long)]
        preview: Option<PathBuf>,
        /// Preview GIF duration in seconds.
        #[cfg(feature = "bake")]
        #[arg(long, default_value_t = 3.0)]
        preview_secs: f32,
    },

    /// Inspect a scene's palette, cycles, and dirty-pixel efficiency.
    Info {
        /// Path to the scene file (.png, .lbm, .bbm, .iff, or .json).
        image: PathBuf,
        /// Optional path to a TOML sidecar.
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum CliScaleMode {
    Cover,
    Contain,
    Integer,
    Stretch,
}

impl From<CliScaleMode> for ScaleMode {
    fn from(v: CliScaleMode) -> Self {
        match v {
            CliScaleMode::Cover => ScaleMode::Cover,
            CliScaleMode::Contain => ScaleMode::Contain,
            CliScaleMode::Integer => ScaleMode::Integer,
            CliScaleMode::Stretch => ScaleMode::Stretch,
        }
    }
}

fn main() {
    let cli = Cli::parse();
    if let Err(err) = dispatch(cli) {
        eprintln!("cyclorama: {err}");
        process::exit(1);
    }
}

/// Makes glibc give the memory of a picture back to the system once it's freed.
///
/// By default, glibc raises its threshold for `mmap` when a large block is freed. The next picture
/// then goes on the heap, where the memory of a large one can stay after switching to a small one.
/// Setting the threshold, here to its default of 128 KiB, keeps it from changing.
#[cfg(feature = "wayland")]
fn return_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `mallopt` only changes a setting of the allocator. If it fails, nothing changes.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
}

/// Refuses to write over a file the command reads from (e.g. `bake wall.png recipe.toml -o wall`).
fn protect_inputs(inputs: &[&Path], outputs: &[&Path]) -> cyclorama::Result<()> {
    for output in outputs {
        // An output that doesn't exist yet can't be one of the inputs.
        let Ok(target) = output.canonicalize() else {
            continue;
        };
        for input in inputs {
            if input.canonicalize().is_ok_and(|p| p == target) {
                return Err(cyclorama::Error::Usage(format!(
                    "output {} would overwrite the input file, pick another name",
                    output.display()
                )));
            }
        }
    }
    Ok(())
}

/// The files for the name `out`, which may already end in `.png` or `.toml`.
fn scene_files(out: &Path) -> (PathBuf, PathBuf) {
    let ends_in = |e: &str| out.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
    let stem = match ends_in("png") || ends_in("toml") {
        true => out.with_extension(""),
        false => out.into(),
    };
    // Not `with_extension`, which would cut a name like "lake 1.5" short.
    let file = |extension: &str| {
        let mut name = stem.clone().into_os_string();
        name.push(extension);
        PathBuf::from(name)
    };
    (file(".png"), file(".toml"))
}

fn dispatch(cli: Cli) -> cyclorama::Result<()> {
    let Some(command) = cli.command else {
        #[cfg(feature = "tui")]
        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            return tui::run();
        }
        let _ = Cli::command().print_help();
        process::exit(2);
    };
    match command {
        Command::Run {
            image,
            config,
            output,
            scale,
            crisp,
            fps,
            blend,
            #[cfg(feature = "tui")]
            background,
        } => {
            #[cfg(not(feature = "wayland"))]
            {
                let _ = (image, config, output, scale, crisp, fps, blend);
                return Err(cyclorama::Error::InvalidScene(
                    "built without the `wayland` feature".into(),
                ));
            }
            #[cfg(feature = "tui")]
            if background {
                // A session of its own, so closing the terminal doesn't end the wallpaper.
                rustix::process::setsid().map_err(std::io::Error::from)?;
            }
            #[cfg(feature = "wayland")]
            {
                return_freed_memory();
                // One without a picture is the last one already, and one for a single screen stays
                // out of it.
                let remember = image.is_some() && output.is_none();
                let wallpaper = match image {
                    Some(image) => Wallpaper::new(&image, config.as_deref())?,
                    None => {
                        let last = Wallpaper::last()?.ok_or_else(|| {
                            cyclorama::Error::Usage(
                                "no wallpaper chosen yet, try: cyclorama run picture.png".into(),
                            )
                        })?;
                        let config = config.or(last.config);
                        Wallpaper::new(&last.image, config.as_deref())?
                    }
                };
                let overrides = Overrides {
                    scale: scale.map(Into::into),
                    crisp,
                    fps,
                    blend,
                };
                // A wallpaper for one screen stays on its own.
                let control_socket = match output {
                    Some(_) => None,
                    None => control::socket_path(),
                };

                if let Some(socket) = &control_socket {
                    let request = Request::Show(wallpaper.clone(), overrides.clone());
                    if control::send(socket, &request)? != Answer::NotRunning {
                        say!(
                            "The running wallpaper now shows {}",
                            wallpaper.image.display()
                        );
                        if remember {
                            wallpaper.remember_or_warn();
                        }
                        return Ok(());
                    }
                }

                let scene = wallpaper.load()?;
                let opts = cyclorama::wayland::RunOptions {
                    wallpaper: Some(wallpaper),
                    remember,
                    output_filter: output,
                    overrides,
                    control_socket,
                };
                cyclorama::wayland::run_wayland(scene, opts)
            }
        }

        Command::Demo {
            out,
            #[cfg(feature = "bake")]
            preview,
            run,
            output,
        } => {
            let scene = generate_demo_scene();
            let mut did_file_output = false;

            if let Some(stem) = out {
                let (png_path, toml_path) = scene_files(&stem);
                scene.save(&png_path, &toml_path)?;
                say!(
                    "Saved demo scene to {} and {}",
                    png_path.display(),
                    toml_path.display()
                );
                did_file_output = true;
            }

            #[cfg(feature = "bake")]
            if let Some(gif_path) = preview {
                cyclorama::bake::export_preview_gif(&scene, &gif_path, 3.0)?;
                say!("Saved preview GIF to {}", gif_path.display());
                did_file_output = true;
            }

            if run || !did_file_output {
                #[cfg(feature = "wayland")]
                {
                    let opts = cyclorama::wayland::RunOptions {
                        output_filter: output,
                        ..Default::default()
                    };
                    cyclorama::wayland::run_wayland(scene, opts)?;
                }
                #[cfg(not(feature = "wayland"))]
                {
                    let _ = output;
                    return Err(cyclorama::Error::InvalidScene(
                        "built without the `wayland` feature".into(),
                    ));
                }
            }
            Ok(())
        }

        #[cfg(feature = "bake")]
        Command::Bake {
            input,
            recipe,
            out,
            preview,
            preview_secs,
        } => {
            let (png_path, toml_path) = scene_files(&out);
            let mut outputs = vec![png_path.as_path(), toml_path.as_path()];
            outputs.extend(preview.as_deref());
            protect_inputs(&[&input, &recipe], &outputs)?;

            let scene = cyclorama::bake::bake_scene(&input, &recipe)?;
            scene.save(&png_path, &toml_path)?;

            let renderer = DirtyRenderer::new(&scene, 1);
            say!(
                "Baked {}x{} scene ({} palette colors, {} cycles, {:.1}% animated pixels)",
                scene.width,
                scene.height,
                scene.palette_len,
                scene.config.cycles.len(),
                renderer.animated_ratio() * 100.0
            );
            say!("  PNG:  {}", png_path.display());
            say!("  TOML: {}", toml_path.display());
            for zone in scene.unused_cycles() {
                eprintln!(
                    "cyclorama: warning: zone '{}' moves nothing. Either no pixels match its shape and filter, or a later zone covers them.",
                    zone.name
                );
            }

            if let Some(gif_path) = preview {
                cyclorama::bake::export_preview_gif(&scene, &gif_path, preview_secs)?;
                say!("  GIF:  {}", gif_path.display());
            }
            Ok(())
        }

        #[cfg(feature = "bake")]
        Command::Grid { input, out } => {
            let out_path = out.unwrap_or_else(|| {
                let stem = input
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("wallpaper");
                input.with_file_name(format!("{stem}_grid.png"))
            });
            protect_inputs(&[&input], &[&out_path])?;
            cyclorama::bake::grid::write_grid_overlay(&input, &out_path)?;
            say!("Wrote 0.0–1.0 coordinate grid to {}", out_path.display());
            Ok(())
        }

        Command::Convert {
            input,
            out,
            #[cfg(feature = "bake")]
            preview,
            #[cfg(feature = "bake")]
            preview_secs,
        } => {
            let (png_path, toml_path) = scene_files(&out);
            #[allow(unused_mut)]
            let mut outputs = vec![png_path.as_path(), toml_path.as_path()];
            #[cfg(feature = "bake")]
            outputs.extend(preview.as_deref());
            protect_inputs(&[&input], &outputs)?;

            let scene = Scene::load(&input, None)?;
            scene.save(&png_path, &toml_path)?;

            let renderer = DirtyRenderer::new(&scene, 1);
            say!(
                "Converted {} ({}x{}, {} palette colors, {} cycles, {:.1}% animated pixels)",
                input.display(),
                scene.width,
                scene.height,
                scene.palette_len,
                scene.config.cycles.len(),
                renderer.animated_ratio() * 100.0
            );
            say!("  PNG:  {}", png_path.display());
            say!("  TOML: {}", toml_path.display());

            #[cfg(feature = "bake")]
            if let Some(gif_path) = preview {
                cyclorama::bake::export_preview_gif(&scene, &gif_path, preview_secs)?;
                say!("  GIF:  {}", gif_path.display());
            }
            Ok(())
        }

        Command::Info { image, config } => {
            let scene = Scene::load(&image, config.as_deref())?;
            let renderer = DirtyRenderer::new(&scene, 1);
            say!("Scene: {} ({}x{})", image.display(), scene.width, scene.height);
            say!("  Palette entries: {}", scene.palette_len);
            say!(
                "  Config: fps={} blend={} scale={:?} crisp={}",
                scene.config.fps, scene.config.blend, scene.config.scale, scene.config.crisp
            );
            say!(
                "  Animated pixels: {} ({:.1}%), damage rects: {}",
                renderer.animated_pixel_count(),
                renderer.animated_ratio() * 100.0,
                renderer.damage_rects().len()
            );
            for c in &scene.config.cycles {
                say!(
                    "  Cycle '{}': {}..={} ({} colors) rate={:.2}/s mode={:?}",
                    c.name,
                    c.low,
                    c.high,
                    c.len(),
                    c.rate,
                    c.mode
                );
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn outputs_never_replace_inputs() {
        let dir = std::env::temp_dir().join("cyclorama_test_protect");
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("wall.png");
        fs::write(&input, b"x").unwrap();
        let _ = fs::remove_file(dir.join("new.png"));

        assert!(protect_inputs(&[&input], &[&dir.join("new.png")]).is_ok());
        assert!(protect_inputs(&[&input], &[&input]).is_err());
        // The same file spelled another way.
        assert!(protect_inputs(&[&input], &[&dir.join("./wall.png")]).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dot_in_the_name_stays() {
        let files = |out| scene_files(Path::new(out));
        let expect = |png: &str, toml: &str| (PathBuf::from(png), PathBuf::from(toml));
        assert_eq!(files("a/lake"), expect("a/lake.png", "a/lake.toml"));
        assert_eq!(files("a/lake 1.5"), expect("a/lake 1.5.png", "a/lake 1.5.toml"));
        assert_eq!(files("lake 1.5.png"), expect("lake 1.5.png", "lake 1.5.toml"));
        assert_eq!(files("lake.TOML"), expect("lake.png", "lake.toml"));
        // The settings are found again.
        let (png, toml) = files("lake 1.5");
        assert_eq!(Scene::sidecar_path_for(&png), toml);
    }
}
