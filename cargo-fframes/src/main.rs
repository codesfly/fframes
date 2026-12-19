//! `cargo fframes new <name>`: creates a video project that renders and previews out of
//! the box.
//!
//! Interactive in a terminal (asks for everything that was not passed as a flag); with
//! `--yes` or without a terminal it never asks and uses defaults, so scripts and AI agents
//! can run it in one command.
use clap::{Parser, Subcommand, ValueEnum};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const FFRAMES_GIT: &str = "https://github.com/codesfly/fframes";
const UPSTREAM_FFRAMES_GIT: &str = "https://github.com/dmtrKovalenko/fframes";
const FFRAMES_RELEASE_VERSION: &str = "1.5.0-zxg.1";

const LIB_SINGLE_SCENE: &str = include_str!("../templates/lib_single_scene.rs.tmpl");
const LIB_MULTI_SCENE: &str = include_str!("../templates/lib_multi_scene.rs.tmpl");
const MAIN_CPU: &str = include_str!("../templates/main_cpu.rs.tmpl");
const MAIN_SKIA: &str = include_str!("../templates/main_skia.rs.tmpl");
const CARGO_TOML: &str = include_str!("../templates/Cargo.toml.tmpl");
const README: &str = include_str!("../templates/README.md.tmpl");
const GITIGNORE: &str = include_str!("../templates/gitignore.tmpl");
const FONT: &[u8] = include_bytes!("../templates/DMSans-Medium.ttf");

#[derive(Debug, Parser)]
#[command(name = "cargo-fframes", about = "fframes project tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create a new video project.
    New(NewArgs),
    /// Print the installed fork version and source repository.
    Version,
    /// Check the public fork for a newer tagged release.
    CheckUpdate,
    /// Pin an existing video project to a tagged fork release.
    Upgrade(UpgradeArgs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Backend {
    /// Built-in tiny-skia renderer: no GPU and no Skia build, but ~10x slower and no preview window.
    Cpu,
    /// Skia on the GPU through Metal (macOS, default there). Skia is downloaded prebuilt.
    SkiaMetal,
    /// Skia on the GPU through Vulkan (default on Linux and Windows).
    SkiaVulkan,
}

impl Backend {
    /// Skia on the platform's native GPU API: fast renders and the real-time `preview` window.
    fn platform_default() -> Self {
        if cfg!(target_os = "macos") {
            Backend::SkiaMetal
        } else {
            Backend::SkiaVulkan
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Template {
    /// One scene that adapts to any format: a greeting that springs in over a moving glow.
    SingleScene,
    /// Two scenes on a 16:9 grid: a product announcement and an animated chart.
    MultiScene,
}

impl Template {
    fn lib(self) -> &'static str {
        match self {
            Template::SingleScene => LIB_SINGLE_SCENE,
            Template::MultiScene => LIB_MULTI_SCENE,
        }
    }

    /// A range worth a contact sheet or a draft render in the README.
    fn strip_range(self) -> &'static str {
        match self {
            Template::SingleScene => "0..2s",
            Template::MultiScene => "DataScene",
        }
    }

    fn entrance_range(self) -> &'static str {
        match self {
            Template::SingleScene => "0..1.5s",
            Template::MultiScene => "ProductScene@0..ProductScene@1.5s",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    /// 1920x1080
    Landscape,
    /// 1080x1920 (reels, shorts, tiktok)
    Portrait,
    /// 1080x1080
    Square,
    /// 3840x2160
    Uhd,
}

impl Format {
    fn size(self) -> (usize, usize) {
        match self {
            Format::Landscape => (1920, 1080),
            Format::Portrait => (1080, 1920),
            Format::Square => (1080, 1080),
            Format::Uhd => (3840, 2160),
        }
    }
}

#[derive(Debug, clap::Args)]
struct NewArgs {
    /// Crate name, e.g. `launch-video`. Also the directory name.
    name: Option<String>,
    /// Title shown in the video.
    #[arg(long)]
    title: Option<String>,
    /// `single-scene` (any format) or `multi-scene` (two scenes, 16:9).
    #[arg(long, value_enum)]
    template: Option<Template>,
    #[arg(long, value_enum)]
    backend: Option<Backend>,
    #[arg(long, value_enum)]
    format: Option<Format>,
    #[arg(long)]
    fps: Option<usize>,
    /// Where to create the project (default: ./<name>).
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Use a local fframes checkout instead of crates.io.
    #[arg(long, conflicts_with = "git")]
    fframes_path: Option<PathBuf>,
    /// Depend on the fork's `main` branch instead of the tagged release matching this tool.
    /// This is for contributors; student projects should keep the default fixed tag.
    #[arg(long)]
    git: bool,
    /// Never ask, use defaults for everything not passed.
    #[arg(short, long)]
    yes: bool,
}

#[derive(Debug, clap::Args)]
struct UpgradeArgs {
    /// Tagged release to install, for example `1.5.0-zxg.2` or `v1.5.0-zxg.2`.
    #[arg(long)]
    version: String,
    /// Project directory containing Cargo.toml (default: current directory).
    #[arg(long, default_value = ".")]
    project: PathBuf,
}

struct Project {
    name: String,
    template: Template,
    title: String,
    backend: Backend,
    width: usize,
    height: usize,
    fps: usize,
    dir: PathBuf,
}

fn main() -> ExitCode {
    // `cargo fframes new` runs `cargo-fframes fframes new`.
    let args = std::env::args()
        .enumerate()
        .filter_map(|(i, arg)| (i != 1 || arg != "fframes").then_some(arg));
    let cli = Cli::parse_from(args);

    let result = match cli.command {
        Command::New(args) => new(args),
        Command::Version => {
            print_version();
            Ok(())
        }
        Command::CheckUpdate => check_update(),
        Command::Upgrade(args) => upgrade(args),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn release_tag(version: &str) -> String {
    format!("v{}", version.trim_start_matches('v'))
}

fn parse_release_version(raw: &str) -> Result<semver::Version, String> {
    let normalized = raw.trim().trim_start_matches('v');
    let version = semver::Version::parse(normalized)
        .map_err(|e| format!("invalid fframes version {raw:?}: {e}"))?;
    if !version
        .pre
        .as_str()
        .split('.')
        .any(|identifier| identifier == "zxg")
    {
        return Err(format!(
            "{raw:?} is not a zixungou fork release (expected a version such as 1.5.0-zxg.1)"
        ));
    }
    Ok(version)
}

fn print_version() {
    println!(
        "cargo-fframes {}\nrelease tag: {}\nrepository: {}",
        env!("CARGO_PKG_VERSION"),
        release_tag(FFRAMES_RELEASE_VERSION),
        FFRAMES_GIT
    );
}

fn remote_release_versions(output: &str) -> Vec<semver::Version> {
    let mut versions: Vec<_> = output
        .lines()
        .filter_map(|line| line.split_once("refs/tags/v").map(|(_, version)| version))
        .filter_map(|version| parse_release_version(version).ok())
        .collect();
    versions.sort();
    versions.dedup();
    versions
}

fn fetch_release_versions() -> Result<Vec<semver::Version>, String> {
    let output = std::process::Command::new("git")
        .args(["ls-remote", "--tags", "--refs", FFRAMES_GIT])
        .output()
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "failed to query {FFRAMES_GIT}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(remote_release_versions(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

fn check_update() -> Result<(), String> {
    let current = parse_release_version(FFRAMES_RELEASE_VERSION)?;
    let latest = fetch_release_versions()?
        .into_iter()
        .next_back()
        .ok_or("the public fork has no tagged zixungou release yet")?;
    if latest > current {
        println!(
            "Update available: v{current} -> v{latest}\n\
             Run: cargo install --locked --force --git {FFRAMES_GIT} --tag v{latest} cargo-fframes\n\
             Then in each video project: cargo fframes upgrade --version v{latest}"
        );
    } else {
        println!("cargo-fframes v{current} is up to date.");
    }
    Ok(())
}

fn is_fframes_dependency(name: &str, item: &toml_edit::Item) -> bool {
    if name == "fframes" || name.starts_with("fframes-") || name.starts_with("fframes_") {
        return true;
    }
    item.as_inline_table()
        .and_then(|table| table.get("package"))
        .and_then(toml_edit::Value::as_str)
        .is_some_and(|package| {
            package == "fframes"
                || package.starts_with("fframes-")
                || package.starts_with("fframes_")
        })
}

fn update_dependency_item(
    name: &str,
    item: &mut toml_edit::Item,
    tag: &str,
) -> Result<bool, String> {
    if !is_fframes_dependency(name, item) {
        return Ok(false);
    }
    if item.as_str().is_some() {
        let mut table = toml_edit::InlineTable::new();
        table.insert("git", FFRAMES_GIT.into());
        table.insert("tag", tag.into());
        *item = toml_edit::value(table);
        return Ok(true);
    }
    if let Some(table) = item.as_inline_table_mut() {
        if table.contains_key("workspace") || table.contains_key("path") {
            return Ok(false);
        }
        if let Some(git) = table.get("git").and_then(toml_edit::Value::as_str)
            && git != FFRAMES_GIT
            && git != UPSTREAM_FFRAMES_GIT
        {
            return Err(format!(
                "dependency {name} uses an unrelated git repository: {git}"
            ));
        }
        for key in ["version", "branch", "rev"] {
            table.remove(key);
        }
        table.insert("git", FFRAMES_GIT.into());
        table.insert("tag", tag.into());
        return Ok(true);
    }
    if let Some(table) = item.as_table_mut() {
        if table.contains_key("workspace") || table.contains_key("path") {
            return Ok(false);
        }
        if let Some(git) = table.get("git").and_then(toml_edit::Item::as_str)
            && git != FFRAMES_GIT
            && git != UPSTREAM_FFRAMES_GIT
        {
            return Err(format!(
                "dependency {name} uses an unrelated git repository: {git}"
            ));
        }
        for key in ["version", "branch", "rev"] {
            table.remove(key);
        }
        table.insert("git", toml_edit::value(FFRAMES_GIT));
        table.insert("tag", toml_edit::value(tag));
        return Ok(true);
    }
    Ok(false)
}

fn update_dependency_table(
    table: &mut dyn toml_edit::TableLike,
    tag: &str,
) -> Result<usize, String> {
    let names: Vec<_> = table.iter().map(|(name, _)| name.to_owned()).collect();
    let mut changed = 0;
    for name in names {
        if update_dependency_item(
            &name,
            table
                .get_mut(&name)
                .expect("dependency key came from this table"),
            tag,
        )? {
            changed += 1;
        }
    }
    Ok(changed)
}

fn update_manifest_table(table: &mut toml_edit::Table, tag: &str) -> Result<usize, String> {
    let mut changed = 0;
    for dependency_table in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(item) = table.get_mut(dependency_table)
            && let Some(dependencies) = item.as_table_like_mut()
        {
            changed += update_dependency_table(dependencies, tag)?;
        }
    }
    if let Some(targets) = table
        .get_mut("target")
        .and_then(toml_edit::Item::as_table_mut)
    {
        for (_, target) in targets.iter_mut() {
            if let Some(target) = target.as_table_mut() {
                changed += update_manifest_table(target, tag)?;
            }
        }
    }
    Ok(changed)
}

fn update_manifest_content(source: &str, version: &semver::Version) -> Result<String, String> {
    let mut document = source
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("invalid Cargo.toml: {e}"))?;
    let changed =
        update_manifest_table(document.as_table_mut(), &release_tag(&version.to_string()))?;
    if changed == 0 {
        return Err(
            "no upgradable fframes dependencies found (workspace/path dependencies are left unchanged)"
                .into(),
        );
    }
    Ok(document.to_string())
}

fn remote_tag_exists(tag: &str) -> Result<(), String> {
    let reference = format!("refs/tags/{tag}");
    let status = std::process::Command::new("git")
        .args([
            "ls-remote",
            "--exit-code",
            "--tags",
            FFRAMES_GIT,
            &reference,
        ])
        .status()
        .map_err(|e| format!("failed to run git: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{tag} is not published at {FFRAMES_GIT}"))
    }
}

fn restore_file(path: &Path, original: Option<&[u8]>) -> Result<(), String> {
    match original {
        Some(content) => std::fs::write(path, content).map_err(|e| e.to_string()),
        None if path.exists() => std::fs::remove_file(path).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

fn upgrade(args: UpgradeArgs) -> Result<(), String> {
    let version = parse_release_version(&args.version)?;
    let tag = release_tag(&version.to_string());
    remote_tag_exists(&tag)?;

    let project = std::path::absolute(&args.project).map_err(|e| e.to_string())?;
    let manifest_path = project.join("Cargo.toml");
    let lock_path = project.join("Cargo.lock");
    let original_manifest = std::fs::read(&manifest_path)
        .map_err(|e| format!("failed to read {}: {e}", manifest_path.display()))?;
    let original_lock = std::fs::read(&lock_path).ok();
    let source = std::str::from_utf8(&original_manifest)
        .map_err(|e| format!("{} is not UTF-8: {e}", manifest_path.display()))?;
    let updated = update_manifest_content(source, &version)?;
    std::fs::write(&manifest_path, updated)
        .map_err(|e| format!("failed to update {}: {e}", manifest_path.display()))?;

    let status = std::process::Command::new("cargo")
        .arg("check")
        .current_dir(&project)
        .status()
        .map_err(|e| format!("failed to run cargo check: {e}"))?;
    if !status.success() {
        restore_file(&manifest_path, Some(&original_manifest))?;
        restore_file(&lock_path, original_lock.as_deref())?;
        return Err(format!(
            "cargo check failed; restored Cargo.toml{}",
            if original_lock.is_some() {
                " and Cargo.lock"
            } else {
                ""
            }
        ));
    }
    println!(
        "Updated {} to {tag} and verified it with cargo check.",
        manifest_path.display()
    );
    Ok(())
}

fn valid_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() => {}
        _ => return Err(format!("\"{name}\" must start with a lowercase letter")),
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(format!("\"{name}\" may only contain a-z, 0-9, - and _"));
    }
    Ok(())
}

fn pascal_case(name: &str) -> String {
    name.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map_or_default(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        })
        .collect()
}

fn title_case(name: &str) -> String {
    name.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map_or_default(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn ask(args: NewArgs) -> Result<Project, String> {
    let interactive =
        !args.yes && std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    let theme = dialoguer::theme::SimpleTheme;
    let prompt_err = |e: dialoguer::Error| e.to_string();

    let name = match args.name {
        Some(name) => name,
        None if interactive => dialoguer::Input::<String>::with_theme(&theme)
            .with_prompt("Project name")
            .default("my-video".into())
            .validate_with(|name: &String| valid_name(name))
            .interact_text()
            .map_err(prompt_err)?,
        None => return Err("pass a project name: cargo fframes new <name>".into()),
    };
    valid_name(&name)?;

    let title = match args.title {
        Some(title) => title,
        None if interactive => dialoguer::Input::<String>::with_theme(&theme)
            .with_prompt("Title shown in the video")
            .default(title_case(&name))
            .interact_text()
            .map_err(prompt_err)?,
        None => title_case(&name),
    };

    let template = match args.template {
        Some(template) => template,
        None if interactive => {
            let items = [
                "single-scene  - one scene that adapts to any format",
                "multi-scene   - two scenes: product announcement and animated chart (16:9)",
            ];
            let choice = dialoguer::Select::with_theme(&theme)
                .with_prompt("Template")
                .items(&items)
                .default(0)
                .interact()
                .map_err(prompt_err)?;
            [Template::SingleScene, Template::MultiScene][choice]
        }
        None => Template::SingleScene,
    };

    let backend = match args.backend {
        Some(backend) => backend,
        None if interactive => {
            let items = [
                "skia-metal   - GPU on macOS: fast renders + preview window",
                "skia-vulkan  - GPU on Linux/Windows (macOS via MoltenVK)",
                "cpu          - no Skia build, slower renders, no preview window",
            ];
            let default = match Backend::platform_default() {
                Backend::SkiaMetal => 0,
                _ => 1,
            };
            let choice = dialoguer::Select::with_theme(&theme)
                .with_prompt("Rendering backend")
                .items(&items)
                .default(default)
                .interact()
                .map_err(prompt_err)?;
            [Backend::SkiaMetal, Backend::SkiaVulkan, Backend::Cpu][choice]
        }
        None => Backend::platform_default(),
    };

    let format = match args.format {
        Some(format) => format,
        None if interactive => {
            let items = [
                "landscape 1920x1080",
                "portrait  1080x1920 (reels, shorts)",
                "square    1080x1080",
                "uhd       3840x2160",
            ];
            let choice = dialoguer::Select::with_theme(&theme)
                .with_prompt("Format")
                .items(&items)
                .default(0)
                .interact()
                .map_err(prompt_err)?;
            [
                Format::Landscape,
                Format::Portrait,
                Format::Square,
                Format::Uhd,
            ][choice]
        }
        None => Format::Landscape,
    };

    let fps = match args.fps {
        Some(fps) => fps,
        None if interactive => {
            let items = ["30", "60", "24", "25"];
            let choice = dialoguer::Select::with_theme(&theme)
                .with_prompt("Frames per second")
                .items(&items)
                .default(0)
                .interact()
                .map_err(prompt_err)?;
            items[choice].parse().expect("fps choices are numbers")
        }
        None => 30,
    };

    let (width, height) = format.size();
    if template == Template::MultiScene && width * 9 != height * 16 {
        return Err(format!(
            "the multi-scene template is laid out for 16:9 (landscape or uhd), not {width}x{height}; \
             use --template single-scene for other formats"
        ));
    }
    let dir = args.dir.unwrap_or_else(|| PathBuf::from(&name));
    Ok(Project {
        name,
        template,
        title,
        backend,
        width,
        height,
        fps,
        dir,
    })
}

/// The fframes repository containing `dir`, if any (its root `Cargo.toml` is a workspace
/// and it has the `fframes` crate).
fn find_fframes_workspace(dir: &Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(dir).ok()?;
    absolute.ancestors().skip(1).find_map(|candidate| {
        let manifest = std::fs::read_to_string(candidate.join("Cargo.toml")).ok()?;
        (manifest.contains("[workspace]") && candidate.join("fframes/Cargo.toml").exists())
            .then(|| candidate.to_path_buf())
    })
}

fn render(template: &str, vars: &[(&str, String)]) -> String {
    vars.iter().fold(template.to_owned(), |text, (key, value)| {
        text.replace(&format!("{{{{{key}}}}}"), value)
    })
}

fn register_workspace_member(root: &Path, member: &str) -> Result<(), String> {
    let manifest_path = root.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&manifest_path).map_err(|e| e.to_string())?;
    if manifest.contains(&format!("\"{member}\"")) {
        return Ok(());
    }
    let members = manifest
        .find("members = [")
        .ok_or("the workspace Cargo.toml has no `members = [` list")?;
    let close = members
        + manifest[members..]
            .find("\n]")
            .ok_or("can not find the end of the workspace members list")?;
    let updated = format!(
        "{}\n    \"{member}\",{}",
        &manifest[..close],
        &manifest[close..]
    );
    std::fs::write(&manifest_path, updated).map_err(|e| e.to_string())
}

fn new(args: NewArgs) -> Result<(), String> {
    let fframes_path = args.fframes_path.clone();
    let from_git = args.git;
    let project = ask(args)?;
    let dir = &project.dir;

    if dir.exists()
        && std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err(format!("{} already exists and is not empty", dir.display()));
    }

    let workspace = find_fframes_workspace(dir);
    let fframes_features = r#"features = ["compile-time-svgtree", "cli"]"#;
    let skia_feature = match project.backend {
        Backend::Cpu => None,
        Backend::SkiaMetal => Some("metal"),
        Backend::SkiaVulkan => Some("vulkan"),
    };

    // Skia renderer and the real-time player (the `preview` command) for GPU backends.
    let skia_deps = |renderer_source: &str, player_source: &str| {
        skia_feature.map_or_default(|f| {
            // The workspace dependency turns default features off already.
            let player_features = if player_source == "workspace = true" {
                format!("features = [\"{f}\", \"audio\"]")
            } else {
                format!("default-features = false, features = [\"{f}\", \"audio\"]")
            };
            format!(
                "fframes_skia_renderer = {{ {renderer_source}, features = [\"{f}\"] }}\n\
                     fframes_native_player = {{ {player_source}, {player_features} }}\n"
            )
        })
    };

    let (fframes_dep, skia_dep, dylib_source, media_path, standalone_tables, run) =
        match (&workspace, &fframes_path) {
            (Some(root), _) => {
                let relative = std::path::absolute(dir)
                    .map_err(|e| e.to_string())?
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                (
                    format!("fframes = {{ workspace = true, {fframes_features} }}"),
                    skia_deps("workspace = true", "workspace = true"),
                    "workspace = true".to_owned(),
                    format!("{relative}/media"),
                    String::new(),
                    format!("cargo run --release -p {} --", project.name),
                )
            }
            (None, source) => {
                let [fframes_source, skia_source, player_source, dylib_source] = match source {
                    Some(path) => {
                        let path = std::path::absolute(path).map_err(|e| e.to_string())?;
                        [
                            "fframes",
                            "fframes-skia-renderer",
                            "fframes-native-player",
                            "fframes-dylib",
                        ]
                        .map(|crate_dir| format!("path = \"{}\"", path.join(crate_dir).display()))
                    }
                    None if from_git => std::array::from_fn(|_| {
                        format!("git = \"{FFRAMES_GIT}\", branch = \"main\"")
                    }),
                    // The fork and cargo-fframes are released together. Student projects pin the
                    // matching public tag so a later main-branch change cannot alter their render.
                    None => std::array::from_fn(|_| {
                        format!(
                            "git = \"{FFRAMES_GIT}\", tag = \"{}\"",
                            release_tag(FFRAMES_RELEASE_VERSION)
                        )
                    }),
                };
                (
                    format!("fframes = {{ {fframes_source}, {fframes_features} }}"),
                    skia_deps(&skia_source, &player_source),
                    dylib_source,
                    "media".to_owned(),
                    include_str!("../templates/standalone.toml.tmpl").to_owned(),
                    "cargo run --release --".to_owned(),
                )
            }
        };

    let (skia_module, skia_ctx, skia_constructor, skia_hint, backend_label) = match project.backend
    {
        Backend::Cpu => ("", "", "", "", "built-in CPU"),
        Backend::SkiaMetal => ("metal", "SkiaMetalCtx", "new_metal", "", "Skia (Metal)"),
        Backend::SkiaVulkan => ("vulkan", "SkiaVulkanCtx", "new_vulkan", "", "Skia (Vulkan)"),
    };

    let lib_name = project.name.replace('-', "_");
    let vars: Vec<(&str, String)> = vec![
        ("crate_name", project.name.clone()),
        ("lib_name", lib_name.clone()),
        ("Struct", pascal_case(&project.name)),
        ("title", project.title.replace('"', "\\\"")),
        ("width", project.width.to_string()),
        ("height", project.height.to_string()),
        ("fps", project.fps.to_string()),
        ("media_path", media_path),
        // Codec features link a static ffmpeg (prebuilt or compiled); Windows links a prebuilt ffmpeg DLL.
        (
            "codecs",
            format!(
                "\n[target.'cfg(not(windows))'.dependencies]\n{}\n",
                fframes_dep.replace(
                    fframes_features,
                    r#"features = ["h264", "libav-agree-gpl"]"#
                )
            ),
        ),
        ("fframes_dep", fframes_dep),
        ("skia_dep", skia_dep),
        ("dylib_dep", dylib_source),
        (
            "dylib_target",
            r#"any(target_os = "macos", target_os = "linux"), not(target_feature = "crt-static")"#
                .to_owned(),
        ),
        ("standalone_tables", standalone_tables),
        ("skia_module", skia_module.to_owned()),
        ("skia_ctx", skia_ctx.to_owned()),
        ("skia_constructor", skia_constructor.to_owned()),
        ("skia_hint", skia_hint.to_owned()),
        ("backend_label", backend_label.to_owned()),
        ("run", run.clone()),
        ("strip_range", project.template.strip_range().to_owned()),
        (
            "entrance_range",
            project.template.entrance_range().to_owned(),
        ),
        // The real-time player only exists in Skia projects.
        (
            "preview_line",
            if project.backend == Backend::Cpu {
                String::new()
            } else {
                format!(
                    "{run} preview                       # real-time GPU window with sound (space, h/l, j/k, q)\n"
                )
            },
        ),
    ];

    let main = if project.backend == Backend::Cpu {
        MAIN_CPU
    } else {
        MAIN_SKIA
    };
    let files = [
        ("Cargo.toml", render(CARGO_TOML, &vars)),
        ("build.rs", include_str!("../templates/build.rs").to_owned()),
        ("src/lib.rs", render(project.template.lib(), &vars)),
        ("src/main.rs", render(main, &vars)),
        ("README.md", render(README, &vars)),
        (".gitignore", render(GITIGNORE, &vars)),
    ];

    for (path, content) in &files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().expect("files are in the project"))
            .map_err(|e| e.to_string())?;
        std::fs::write(&path, content).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(dir.join("media")).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("media/DMSans-Medium.ttf"), FONT).map_err(|e| e.to_string())?;

    if let Some(root) = &workspace {
        let member = std::path::absolute(dir)
            .map_err(|e| e.to_string())?
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        register_workspace_member(root, &member)?;
    }

    let cd = format!("cd {}", dir.display());
    println!(
        "Created {} ({}x{} @ {} fps, {backend_label})",
        dir.display(),
        project.width,
        project.height,
        project.fps
    );
    if workspace.is_some() {
        println!("Added it to the fframes workspace members.");
    }
    println!(
        "\nNext:\n  {cd}\n  {run} timeline\n  {run} frame 1s,50%,end   # writes frames/*.png\n  {run} strip -n 12        # writes strip.png{preview}\n  {run} render             # writes out.mp4",
        preview = if project.backend == Backend::Cpu {
            String::new()
        } else {
            format!("\n  {run} preview            # real-time GPU window with sound")
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(pascal_case("launch-video_2"), "LaunchVideo2");
        assert_eq!(title_case("launch-video"), "Launch Video");
        assert!(valid_name("launch-video").is_ok());
        assert!(valid_name("Launch").is_err());
        assert!(valid_name("1video").is_err());
        assert!(valid_name("my video").is_err());
    }

    #[test]
    fn release_versions_are_zixungou_tags() {
        assert_eq!(
            parse_release_version("v1.5.0-zxg.2").unwrap().to_string(),
            "1.5.0-zxg.2"
        );
        assert!(parse_release_version("1.5.0").is_err());
        assert!(parse_release_version("v1.5.0-beta.1").is_err());
        let versions = remote_release_versions(
            "a\trefs/tags/v1.5.0\nb\trefs/tags/v1.5.0-zxg.2\nc\trefs/tags/v1.5.0-zxg.10\n",
        );
        assert_eq!(
            versions
                .into_iter()
                .map(|version| version.to_string())
                .collect::<Vec<_>>(),
            ["1.5.0-zxg.2", "1.5.0-zxg.10"]
        );
    }

    #[test]
    fn upgrade_rewrites_all_fork_dependencies_and_preserves_features() {
        let source = r#"
[dependencies]
fframes = { version = "=1.5.0", features = ["cli"] }
renamed = { package = "fframes-native-player", git = "https://github.com/dmtrKovalenko/fframes", branch = "main", optional = true }
unrelated = "1"

[target.'cfg(not(windows))'.dependencies]
fframes = { git = "https://github.com/codesfly/fframes", rev = "abc", features = ["h264"] }

[target.'cfg(unix)'.dependencies]
fframes-dylib = { path = "../fframes-dylib" }
"#;
        let version = parse_release_version("1.5.0-zxg.3").unwrap();
        let updated = update_manifest_content(source, &version).unwrap();
        assert_eq!(updated.matches("tag = \"v1.5.0-zxg.3\"").count(), 3);
        assert_eq!(
            updated
                .matches("git = \"https://github.com/codesfly/fframes\"")
                .count(),
            3
        );
        assert!(!updated.contains("branch = "));
        assert!(!updated.contains("rev = "));
        assert!(updated.contains("features = [\"cli\"]"));
        assert!(updated.contains("features = [\"h264\"]"));
        assert!(updated.contains("fframes-dylib = { path = \"../fframes-dylib\" }"));
        assert!(updated.contains("unrelated = \"1\""));
    }

    #[test]
    fn standalone_videos_use_the_shared_engine_by_default() {
        let dir = std::env::temp_dir().join(format!("fframes-template-{}", std::process::id()));
        for (name, flags) in [("platform", &[][..]), ("cpu", &["--backend", "cpu"][..])] {
            let project = dir.join(name);
            let cli = Cli::parse_from(
                ["cargo-fframes", "new", name, "--yes", "--dir"]
                    .into_iter()
                    .chain([project.to_str().unwrap()])
                    .chain(flags.iter().copied()),
            );
            let Command::New(args) = cli.command else {
                unreachable!()
            };
            new(args).unwrap();
            let manifest = std::fs::read_to_string(project.join("Cargo.toml")).unwrap();
            assert!(manifest.contains("default = [\"dynamic-linking\"]"));
            assert!(manifest.contains(&format!(
                "fframes-dylib = {{ git = \"{FFRAMES_GIT}\", tag = \"{}\", optional = true }}",
                release_tag(FFRAMES_RELEASE_VERSION)
            )));
            assert!(manifest.contains("[profile.release]\nincremental = true\ncodegen-units = 16"));
            assert!(!manifest.contains("debug ="));
            let main = std::fs::read_to_string(project.join("src/main.rs")).unwrap();
            assert!(main.contains("use fframes_dylib as _;"));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn templates_have_no_unknown_placeholders() {
        let vars: Vec<(&str, String)> = [
            "crate_name",
            "lib_name",
            "Struct",
            "title",
            "width",
            "height",
            "fps",
            "media_path",
            "fframes_dep",
            "codecs",
            "skia_dep",
            "dylib_dep",
            "dylib_target",
            "standalone_tables",
            "skia_module",
            "skia_ctx",
            "skia_constructor",
            "skia_hint",
            "backend_label",
            "run",
            "preview_line",
            "strip_range",
            "entrance_range",
        ]
        .into_iter()
        .map(|k| (k, "x".to_owned()))
        .collect();
        for template in [
            LIB_SINGLE_SCENE,
            LIB_MULTI_SCENE,
            MAIN_CPU,
            MAIN_SKIA,
            CARGO_TOML,
            README,
            GITIGNORE,
        ] {
            let rendered = render(template, &vars);
            assert!(
                !rendered.contains("{{"),
                "unreplaced placeholder in:\n{rendered}"
            );
        }
    }
}
