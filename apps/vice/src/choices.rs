//! What the window asks, and `PascalVice.ini`, which remembers the answers.

use std::fmt::Write;
use std::path::PathBuf;

/// One question with a fixed set of answers.
pub struct Question {
    /// Its name in `vice.ini`.
    pub key: &'static str,
    pub label: &'static str,
    /// Shown below the questions while this one is selected.
    pub hint: &'static str,
    pub answers: &'static [Answer],
}

pub struct Answer {
    /// As `vice.ini` has it.
    pub name: &'static str,
    /// As the window shows it.
    pub text: &'static str,
    /// The engine's switches it stands for.
    pub switches: &'static [(&'static str, &'static str)],
}

const fn answer(
    name: &'static str,
    text: &'static str,
    switches: &'static [(&'static str, &'static str)],
) -> Answer {
    Answer {
        name,
        text,
        switches,
    }
}

/// A starting point for the settings rows. `Auto` picks one of the five
/// tiers for this PC; `Custom` means a row was changed by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Auto,
    Potato,
    Low,
    Balanced,
    Quality,
    Ultra,
    Custom,
}

impl Preset {
    /// The presets in the order the window lists them.
    pub const OFFERED: [Preset; 7] = [
        Preset::Auto,
        Preset::Potato,
        Preset::Low,
        Preset::Balanced,
        Preset::Quality,
        Preset::Ultra,
        Preset::Custom,
    ];

    /// Its name in `vice.ini`.
    pub const fn name(self) -> &'static str {
        match self {
            Preset::Auto => "auto",
            Preset::Potato => "potato",
            Preset::Low => "low",
            Preset::Balanced => "balanced",
            Preset::Quality => "quality",
            Preset::Ultra => "ultra",
            Preset::Custom => "custom",
        }
    }

    /// As the window shows it.
    pub const fn label(self) -> &'static str {
        match self {
            Preset::Auto => "Auto (this PC)",
            Preset::Potato => "Potato (60 shown)",
            Preset::Low => "Low",
            Preset::Balanced => "Balanced",
            Preset::Quality => "Quality",
            Preset::Ultra => "Ultra",
            Preset::Custom => "Custom",
        }
    }

    pub fn from_name(text: &str) -> Option<Self> {
        Self::OFFERED.into_iter().find(|p| p.name() == text)
    }

    /// Where it sits in the window's list.
    pub fn index(self) -> usize {
        Self::OFFERED.iter().position(|&p| p == self).unwrap_or(6)
    }

    pub fn from_index(index: usize) -> Self {
        Self::OFFERED.get(index).copied().unwrap_or(Preset::Custom)
    }
}

/// What this processor can run, for the `Auto` preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuTier {
    /// AVX2 and FMA: Haswell / Excavator and newer.
    Avx2,
    /// AVX without AVX2: Sandy Bridge, Ivy Bridge, Bulldozer.
    Avx1,
    /// No AVX, but x86-64-v2: Nehalem, Westmere.
    PreAvx,
    /// SSE4.1 only: Core 2 Penryn and later without AVX.
    Core2,
    /// Older than SSE4.1.
    Older,
}

pub fn cpu_tier() -> CpuTier {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
            return CpuTier::Avx2;
        }
        if std::arch::is_x86_feature_detected!("avx")
            && std::arch::is_x86_feature_detected!("sse4.2")
            && std::arch::is_x86_feature_detected!("popcnt")
        {
            return CpuTier::Avx1;
        }
        if std::arch::is_x86_feature_detected!("sse4.2") && std::arch::is_x86_feature_detected!("popcnt") {
            return CpuTier::PreAvx;
        }
        if std::arch::is_x86_feature_detected!("sse4.1") && std::arch::is_x86_feature_detected!("ssse3") {
            return CpuTier::Core2;
        }
        CpuTier::Older
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        CpuTier::Avx2
    }
}

const TEXTURES: usize = 4;

pub static QUESTIONS: [Question; 14] = [
    Question {
        key: "quality",
        label: "Upscaling",
        hint: "How much of the resolution is really drawn; the upscaler fills in the rest. Lower is faster and softer. With a frame-rate target this is where it starts: it goes lower only when it must.",
        answers: &[
            answer("best", "Native", &[("LARP_UPSCALER_SCALE", "1.0")]),
            answer(
                "high",
                "Quality+ (recommended)",
                &[("LARP_UPSCALER_SCALE", "0.8")],
            ),
            answer("medium", "Quality", &[("LARP_UPSCALER_SCALE", "0.667")]),
            answer("balanced", "Balanced", &[("LARP_UPSCALER_SCALE", "0.58")]),
            answer("low", "Performance", &[("LARP_UPSCALER_SCALE", "0.5")]),
            answer("ultra", "Ultra performance", &[("LARP_UPSCALER_SCALE", "0.333")]),
        ],
    },
    Question {
        key: "upscaler",
        label: "Upscaler",
        hint: "What fills in the rest of the picture. FSR (AMD) is the lightest and runs on every card. XeSS (Intel) is sharper on Intel Arc and also runs on other cards, a little slower there. Auto: XeSS on Intel cards, FSR on the rest.",
        answers: &[
            answer("auto", "Auto (recommended)", &[]),
            answer("fsr", "FSR (AMD)", &[("LARP_UPSCALER", "fsr")]),
            answer("xess", "XeSS (Intel)", &[("LARP_UPSCALER", "xess")]),
        ],
    },
    Question {
        key: "frames",
        label: "Frame generation",
        hint: "Adds pictures between the real ones: smoother, and the game reacts a little later. GTX 10 cards (this build's own frame generation) show 2x at most; 3x and 4x need an RTX 40/50 card's DLSS-G. Auto starts at 2x and goes higher only where the card can.",
        answers: &[
            answer("off", "Off", &[("LARP_FRAME_GENERATION", "off")]),
            answer("2x", "2x", &[("LARP_FRAME_GENERATION", "2x"), ("LARP_SWAPCHAIN_BUFFERS", "4")]),
            answer("3x (RTX 40/50)", "3x", &[("LARP_FRAME_GENERATION", "3x"), ("LARP_SWAPCHAIN_BUFFERS", "4")]),
            answer("4x (RTX 40/50)", "4x", &[("LARP_FRAME_GENERATION", "4x"), ("LARP_SWAPCHAIN_BUFFERS", "4")]),
            answer(
                "auto",
                "Auto (recommended)",
                &[
                    ("LARP_FRAME_GENERATION", "2x"),
                    ("LARP_SWAPCHAIN_BUFFERS", "4"),
                    ("LARP_TARGET_FG", "auto"),
                ],
            ),
        ],
    },
    Question {
        key: "generator",
        label: "Frame generator",
        hint: "What draws the added pictures. MVFG is this build's own. XeSS (Intel) runs at 2x on NVIDIA and AMD cards; 3x and 4x with it need Intel Arc. FSR (AMD) runs at 2x on any card. Auto: MVFG.",
        answers: &[
            answer("auto", "Auto (recommended)", &[("LARP_FRAME_GENERATOR", "mvfg")]),
            answer("mvfg", "MVFG (built in)", &[("LARP_FRAME_GENERATOR", "mvfg")]),
            answer("xess", "XeSS (Intel)", &[("LARP_FRAME_GENERATOR", "xess")]),
            answer("fsr", "FSR (AMD)", &[("LARP_FRAME_GENERATOR", "fsr")]),
        ],
    },
    Question {
        key: "textures",
        label: "Textures",
        hint: "More than the card's memory can hold makes the game stutter.",
        answers: &[
            answer("high", "High (8 GB cards)", &[("LARP_TEXTURE_DETAIL", "0")]),
            answer(
                "medium",
                "Medium (6 GB cards)",
                &[("LARP_TEXTURE_DETAIL", "1")],
            ),
            answer("low", "Low (4 GB cards)", &[("LARP_TEXTURE_DETAIL", "2")]),
        ],
    },
    Question {
        key: "shadows",
        label: "Shadows",
        hint: "Near only is faster, but shadows further away are missing.",
        answers: &[
            answer(
                "all",
                "All (recommended)",
                &[("LARP_SKIP_SHADOW_MESH", "0")],
            ),
            answer("near", "Near only", &[("LARP_SKIP_SHADOW_MESH", "keep=1")]),
        ],
    },
    Question {
        key: "crowds",
        label: "Traffic and people",
        hint: "Fewer is easier on the processor, above all in the city.",
        answers: &[
            answer(
                "fewer",
                "Fewer (recommended)",
                &[
                    ("LARP_CROWD_DENSITY", "0.45"),
                    ("LARP_TRAFFIC_DENSITY", "0.45"),
                ],
            ),
            answer("all", "All", &[]),
        ],
    },
    Question {
        key: "screen",
        label: "Screen",
        hint: "Alt+Enter switches between the two while you play.",
        answers: &[
            answer(
                "full",
                "Full screen (borderless)",
                &[("LARP_DISPLAY_MODE", "borderless")],
            ),
            answer("window", "Window", &[("LARP_DISPLAY_MODE", "windowed")]),
        ],
    },
    Question {
        key: "target",
        label: "Frame-rate target",
        hint: "Frames shown each second, generated ones included. To reach it the game lowers the render scale (softer picture), then detail, step by step. Off keeps the settings you picked.",
        answers: &[
            answer("off", "Off", &[]),
            answer("screen", "Your screen's refresh rate", &[]),
            answer("60", "60 fps", &[]),
            answer("90", "90 fps", &[]),
            answer("120", "120 fps", &[]),
            answer("144", "144 fps", &[]),
            answer("165", "165 fps", &[]),
            answer("240", "240 fps", &[]),
        ],
    },
    Question {
        key: "night",
        label: "Night lighting",
        hint: "Faster skips three lighting programs, which leaves daylight in bounced light: white cars and roads after dark. Correct costs about 1 ms a frame.",
        answers: &[
            answer(
                "correct",
                "Correct (recommended)",
                &[("LARP_SKIP_PIPELINES", "")],
            ),
            answer(
                "faster",
                "Faster",
                &[(
                    "LARP_SKIP_PIPELINES",
                    "f22a76fcb967ee59,b58eb3ca6ee46427,f607780aa8e502d0",
                )],
            ),
        ],
    },
    Question {
        key: "addons",
        label: "Add-ons",
        hint: "Ultimate Edition adds premium vehicles, weapons, apparel and actions; Vintage Vice City adds the '55 Vapid Stanier, garage, outfits and a weapon pattern. Items arrive as the story progresses. Choose Standard for the base game only.",
        answers: &[
            answer(
                "all",
                "Ultimate + Vintage Vice City",
                &[("LARP_OWNED", "9PN4LLBR8RCH,9PLVSSH8849X")],
            ),
            answer(
                "ultimate",
                "Ultimate Edition only",
                &[("LARP_OWNED", "9PN4LLBR8RCH")],
            ),
            answer("none", "Standard (no add-ons)", &[("LARP_OWNED", "")]),
        ],
    },
    Question {
        key: "share",
        label: "Share stats",
        hint: "Off unless you turn it on. When on, after you quit the game one report goes to the PascalVice survey: card, CPU, resolution, these settings and frame times. No name, IP or path.",
        answers: &[answer("off", "Off", &[]), answer("on", "On", &[])],
    },
    // Last, so that the survey's list of answers keeps its order.
    Question {
        key: "hang_guard",
        label: "Hang workaround",
        hint: "For GTX 10 cards that crash with 0x887A0006. Neither is a proven fix. Light is faster but less tested: if it still crashes, use On. Leave it off if you have no crashes.",
        answers: &[
            answer("off", "Off", &[]),
            answer("on", "On (slower)", &[("LARP_MESH_DRAIN", "all:8")]),
            answer("light", "Light (indexed drawing off)", &[("LARP_MESH_INDEXED", "0")]),
        ],
    },
    Question {
        key: "vsync",
        label: "VSync",
        hint: "On stops tearing: the screen shows whole pictures only. The game can react a little later, and the frame rate cannot go above the screen's refresh rate.",
        answers: &[
            answer("off", "Off", &[]),
            answer("on", "On", &[("LARP_VSYNC", "1")]),
        ],
    },
];

/// Switches that the engine's menu (F10) has a row for and that the launcher
/// only suggests: the switch, the row's key in the engine's `settings.ini`.
/// Given as a switch, the row would be locked in the game.
const ROWS: [(&str, &str); 5] = [
    ("LARP_UPSCALER", "upscaler"),
    ("LARP_UPSCALER_SCALE", "upscaler_mode"),
    ("LARP_FRAME_GENERATION", "frame_generation"),
    ("LARP_FRAME_GENERATOR", "frame_generator"),
    ("LARP_SHARPENING", "upscaler_sharpening"),
];

/// A switch's value as `settings.ini` has it.
fn row_text(switch: &str, value: &str) -> String {
    let text = match (switch, value) {
        ("LARP_UPSCALER_SCALE", "1.0") => "native",
        ("LARP_UPSCALER_SCALE", "0.667") => "quality",
        ("LARP_UPSCALER_SCALE", "0.58") => "balanced",
        ("LARP_UPSCALER_SCALE", "0.5") => "performance",
        ("LARP_UPSCALER_SCALE", "0.333") => "ultra performance",
        _ => value,
    };
    text.to_owned()
}

/// Where [`QUESTIONS`] keeps the add-ons answer.
const ADDONS: usize = 10;
/// Where [`QUESTIONS`] keeps the survey answer.
pub const SHARE: usize = 11;
/// Where [`QUESTIONS`] keeps the hang workaround, and its answer "on".
pub const HANG_GUARD: usize = 12;
pub const GUARDED: usize = 1;
#[cfg(test)]
const SHADOWS: usize = 5;
#[cfg(test)]
const CROWDS: usize = 6;
#[cfg(test)]
const VSYNC: usize = 13;
const UPSCALER: usize = 1;
const FRAMES: usize = 2;
#[cfg(test)]
const GENERATOR: usize = 3;
const TARGET: usize = 8;

pub type Size = (u32, u32);

/// The resolutions the engine takes, smallest first.
const SIZES: [Size; 24] = [
    (1280, 720),
    (1280, 800),
    (1280, 960),
    (1440, 900),
    (1600, 900),
    (1440, 1080),
    (1664, 936),
    (1680, 1050),
    (1600, 1200),
    (1920, 1080),
    (1920, 1200),
    (2560, 1080),
    (2160, 1440),
    (2560, 1440),
    (2560, 1600),
    (3840, 1080),
    (3440, 1440),
    (2880, 1800),
    (2880, 1920),
    (3840, 1600),
    (3840, 2160),
    (5120, 1440),
    (3840, 2400),
    (5120, 2160),
];

/// The resolutions to offer: all of them, of every shape. Those larger than
/// the screen are scaled down to it, which looks calmer; those of another
/// shape get black bars.
pub fn sizes() -> Vec<Size> {
    SIZES.to_vec()
}

/// The shape of a resolution, as people name it.
pub fn shape(size: Size) -> &'static str {
    let r = f64::from(size.0) / f64::from(size.1.max(1));
    [
        (4.0 / 3.0, "4:3"),
        (1.5, "3:2"),
        (1.6, "16:10"),
        (16.0 / 9.0, "16:9"),
        (2.39, "21:9"),
        (32.0 / 9.0, "32:9"),
    ]
    .into_iter()
    .min_by(|a, b| (a.0 - r).abs().total_cmp(&(b.0 - r).abs()))
    .map_or("", |(_, name)| name)
}

/// The resolutions of the screen's shape, else those of a 16:9 one.
fn shaped(screen: Size) -> Vec<Size> {
    let shape = |(w, h): Size| f64::from(w) / f64::from(h.max(1));
    let of = |wanted: f64| -> Vec<Size> {
        SIZES
            .into_iter()
            .filter(|&s| (shape(s) / wanted - 1.0).abs() < 0.03)
            .collect()
    };
    let own = of(shape(screen));
    if own.is_empty() { of(16.0 / 9.0) } else { own }
}

/// The largest offered resolution of `pixels` that fits the screen, following
/// the screen's shape when one exists; when the screen's shape has nothing
/// that small (21:9 at 1280x720, say), a smaller resolution of another shape
/// with bars is chosen instead of a too-large one.
fn fit_size(screen: Size, pixels: u32) -> Size {
    let offered = shaped(screen);
    let ceiling = pixels.min(screen.0.saturating_mul(screen.1).max(1));
    let fits = |&&(w, h): &&Size| w.saturating_mul(h) <= ceiling;
    offered
        .iter()
        .rev()
        .find(fits)
        .or_else(|| SIZES.iter().rev().find(|s| fits(s)))
        .or(offered.first())
        .copied()
        .unwrap_or((1664, 936))
}

/// A resolution as text, such as `1920x1080`, if the engine takes it.
pub fn size(text: &str) -> Option<Size> {
    let (w, h) = text.split_once(['x', 'X'])?;
    let size = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    SIZES.contains(&size).then_some(size)
}

/// The names and values in the text of `vice.ini`.
fn lines(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with([';', '#', '[']))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
}

/// The engine switches among them.
pub fn extras(text: &str) -> Vec<(String, String)> {
    let own = |key: &str| {
        key.get(..5)
            .is_some_and(|k| k.eq_ignore_ascii_case("LARP_"))
    };
    lines(text)
        .filter(|(key, _)| own(key))
        .map(|(key, value)| (key.to_ascii_uppercase(), value.to_owned()))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    /// The folder with the title's program; empty until it is chosen.
    pub game: PathBuf,
    /// The screen's refresh rate, for the target "Your screen's refresh
    /// rate"; not kept in the file.
    pub refresh: u32,
    pub size: Size,
    /// The preset the rows follow; `Custom` after a row is changed by hand.
    pub preset: Preset,
    /// For each of [`QUESTIONS`], which of its answers.
    pub answers: [usize; QUESTIONS.len()],
    /// The one request for administrator rights was turned down.
    pub declined_admin: bool,
    /// Engine switches the player added to `vice.ini`, in its order.
    pub extras: Vec<(String, String)>,
    /// The graphics card is Intel's: Auto picks XeSS; not kept in the file.
    pub intel: bool,
}

impl Choices {
    /// What the window starts with: the settings tested on a 6 GB card, with
    /// lighter or heavier textures and resolution for cards of another size.
    pub fn suggested(card_gib: Option<f64>, screen: Size) -> Self {
        let (textures, pixels) = match card_gib {
            Some(g) if g < 4.5 => (2, 1280 * 720),
            Some(g) if g > 7.5 => (0, 1920 * 1080),
            _ => (1, 1664 * 936),
        };
        let offered = shaped(screen);
        let size = offered
            .iter()
            .rev()
            .find(|(w, h)| w * h <= pixels)
            .or(offered.first());
        let mut answers = [1, 0, 4, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        answers[TEXTURES] = textures;
        Self {
            game: PathBuf::new(),
            refresh: 60,
            size: size.copied().unwrap_or((1664, 936)),
            preset: Preset::Custom,
            answers,
            declined_admin: false,
            extras: Vec::new(),
            intel: false,
        }
    }

    /// What the window starts with on this PC: the `Auto` preset, which picks
    /// one of Potato, Low, Balanced, Quality or Ultra from the card's memory,
    /// the processor and its cores.
    pub fn suggested_for(card_gib: Option<f64>, screen: Size, cpu: CpuTier, cores: usize) -> Self {
        let mut choices = Self::suggested(card_gib, screen);
        choices.preset = Preset::Auto;
        choices.apply_preset(Preset::Auto, card_gib, screen, cpu, cores);
        choices
    }

    /// The preset `Auto` stands for on a PC like this.
    fn auto_preset(card_gib: Option<f64>, cpu: CpuTier, cores: usize) -> Preset {
        if matches!(cpu, CpuTier::PreAvx | CpuTier::Core2 | CpuTier::Older) {
            return Preset::Potato;
        }
        if card_gib.is_some_and(|g| g < 4.5) {
            return Preset::Potato;
        }
        if cpu == CpuTier::Avx1 {
            return Preset::Low;
        }
        match card_gib {
            Some(g) if g > 11.5 && cores >= 8 => Preset::Ultra,
            Some(g) if g > 7.5 => Preset::Quality,
            _ => Preset::Balanced,
        }
    }

    /// Sets the rows a preset stands for and returns the preset actually
    /// used: `Auto` resolves to one of the tiers for this PC. Rows the
    /// presets do not name (screen mode, add-ons, sharing, hang workaround,
    /// VSync) keep what the player chose.
    pub fn apply_preset(
        &mut self,
        preset: Preset,
        card_gib: Option<f64>,
        screen: Size,
        cpu: CpuTier,
        cores: usize,
    ) -> Preset {
        let used = if preset == Preset::Auto {
            Self::auto_preset(card_gib, cpu, cores)
        } else {
            preset
        };
        if used == Preset::Custom {
            self.preset = Preset::Custom;
            return Preset::Custom;
        }
        let (pixels, quality, upscaler, textures, shadows, crowds, target) = match used {
            Preset::Potato => (1280 * 720, "ultra", "fsr", "low", "near", "fewer", "60"),
            Preset::Low => (1280 * 720, "low", "auto", "low", "near", "fewer", "60"),
            Preset::Balanced => (1664 * 936, "medium", "auto", "medium", "all", "fewer", "60"),
            Preset::Quality => (1920 * 1080, "high", "auto", "high", "all", "fewer", "screen"),
            Preset::Ultra => (2560 * 1440, "high", "auto", "high", "all", "all", "screen"),
            Preset::Auto | Preset::Custom => unreachable!(),
        };
        self.size = fit_size(screen, pixels);
        for (key, name) in [
            ("quality", quality),
            ("upscaler", upscaler),
            ("frames", "auto"),
            ("generator", "auto"),
            ("textures", textures),
            ("shadows", shadows),
            ("crowds", crowds),
            ("target", target),
            ("night", "correct"),
        ] {
            self.set_answer(key, name);
        }
        self.preset = preset;
        used
    }

    /// Sets the answer named `name` to the question `key`, if both exist.
    fn set_answer(&mut self, key: &str, name: &str) {
        let Some(q) = QUESTIONS.iter().position(|q| q.key == key) else { return };
        let Some(a) = QUESTIONS[q].answers.iter().position(|a| a.name == name) else { return };
        self.answers[q] = a;
    }

    /// Whether nothing asks for the hang workaround: not its row, and no line
    /// of the player's own, whatever it says.
    pub fn unguarded(&self) -> bool {
        let row = self.switches().into_iter().map(|(name, _)| name);
        let own = self.extras.iter().map(|(name, _)| name.as_str());
        !row.chain(own).any(|name| name == "LARP_MESH_DRAIN")
    }

    /// The answers `vice.ini` holds; `self`'s where it has none, or none that
    /// is known.
    pub fn with(mut self, text: &str) -> Self {
        self.extras = extras(text);
        for (key, value) in lines(text) {
            match key {
                "game" => self.game = value.into(),
                "resolution" => self.size = size(value).unwrap_or(self.size),
                "preset" => self.preset = Preset::from_name(value).unwrap_or(Preset::Custom),
                "declined_admin" => self.declined_admin = value == "yes",
                _ => {
                    let answer = QUESTIONS.iter().position(|q| q.key == key).and_then(|q| {
                        let known = QUESTIONS[q].answers.iter();
                        known
                            .into_iter()
                            .position(|a| a.name == value)
                            .map(|a| (q, a))
                    });
                    if let Some((q, a)) = answer {
                        self.answers[q] = a;
                    }
                }
            }
        }
        self
    }

    /// The text of `vice.ini`.
    pub fn text(&self) -> String {
        let mut out =
            String::from("; What PascalVice asked last time. Delete this file to start over.\r\n");
        let _ = write!(out, "game = {}\r\n", self.game.display());
        let _ = write!(out, "resolution = {}x{}\r\n", self.size.0, self.size.1);
        let _ = write!(out, "preset = {}\r\n", self.preset.name());
        for (question, &a) in QUESTIONS.iter().zip(&self.answers) {
            let _ = write!(out, "{} = {}\r\n", question.key, question.answers[a].name);
        }
        if self.declined_admin {
            out.push_str("declined_admin = yes\r\n");
        }
        out.push_str("\r\n; Engine switches of your own, one a line: LARP_NAME = value\r\n");
        for (name, value) in &self.extras {
            let _ = write!(out, "{name} = {value}\r\n");
        }
        out
    }

    /// The player turned the performance survey on.
    pub fn shares(&self) -> bool {
        QUESTIONS[SHARE].answers[self.answers[SHARE]].name == "on"
    }

    /// The frame-rate target the player asked for, in pictures shown a
    /// second, if any.
    pub fn target(&self) -> Option<u32> {
        match QUESTIONS[TARGET].answers[self.answers[TARGET]].name {
            "off" => None,
            "screen" => Some(self.refresh.clamp(30, 360)),
            n => n.parse().ok(),
        }
    }

    /// The row of the engine's menu that `switch` only suggests a value for,
    /// if it has one. A line of the player's own stays fixed, and so do the two
    /// that a frame-rate target changes by itself.
    pub fn row(&self, switch: &str) -> Option<&'static str> {
        let targets = ["LARP_UPSCALER_SCALE", "LARP_FRAME_GENERATION"];
        if self.extras.iter().any(|(name, _)| name == switch)
            || (self.target().is_some() && targets.contains(&switch))
        {
            return None;
        }
        ROWS.iter().find(|(name, _)| *name == switch).map(|&(_, key)| key)
    }

    /// The values suggested for the rows of the engine's menu, by their keys in
    /// `settings.ini`, out of the switches `given`.
    pub fn rows<'a>(
        &self,
        given: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Vec<(&'static str, String)> {
        given
            .into_iter()
            .filter_map(|(switch, value)| Some((self.row(switch)?, row_text(switch, value))))
            .collect()
    }

    /// Takes over what the player chose in the engine's menu: the answer that
    /// stands for `value` in the row `key`. A value no answer has is left alone.
    pub fn follow(&mut self, key: &str, value: &str) {
        let Some(&(switch, _)) = ROWS.iter().find(|(_, row)| *row == key) else { return };
        let stands = |a: &Answer| {
            a.switches.iter().any(|&(k, v)| k == switch && row_text(k, v).eq_ignore_ascii_case(value))
        };
        let now = self.switches().into_iter().rfind(|(k, _)| *k == switch);
        if now.is_some_and(|(k, v)| row_text(k, &v).eq_ignore_ascii_case(value)) {
            return;
        }
        let mut changed = false;
        for (question, answer) in QUESTIONS.iter().zip(&mut self.answers) {
            if let Some(found) = question.answers.iter().position(stands)
                && *answer != found
            {
                *answer = found;
                changed = true;
            }
        }
        if changed {
            self.preset = Preset::Custom;
        }
    }

    /// The engine's switches for these answers, without paths and extras.
    pub fn switches(&self) -> Vec<(&'static str, String)> {
        let mut all: Vec<(&'static str, String)> = QUESTIONS
            .iter()
            .zip(&self.answers)
            .flat_map(|(q, &a)| q.answers[a].switches.iter())
            .map(|&(k, v)| (k, v.to_owned()))
            .collect();
        if QUESTIONS[UPSCALER].answers[self.answers[UPSCALER]].name == "auto" {
            all.push(("LARP_UPSCALER", (if self.intel { "xess" } else { "fsr" }).to_owned()));
        }
        if let Some(fps) = self.target() {
            // Without frame generation the target counts the frames drawn;
            // with it, the pictures shown, whatever the multiplier.
            let off = QUESTIONS[FRAMES].answers[self.answers[FRAMES]].name == "off";
            all.push((if off { "LARP_TARGET_FPS" } else { "LARP_TARGET_SHOWN" }, fps.to_string()));
        } else {
            all.retain(|(k, _)| *k != "LARP_TARGET_FG");
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tested() -> Choices {
        Choices::suggested(Some(6.0), (1920, 1080))
    }

    #[test]
    fn the_survey_starts_off_and_is_kept() {
        assert_eq!(QUESTIONS[SHARE].key, "share");
        assert!(!tested().shares());
        assert!(tested().with("share = on\r\n").shares());
        assert!(tested().with("share = on").text().contains("share = on"));
    }

    #[test]
    fn the_hang_workaround_is_offered_only_where_nothing_asks_for_it() {
        assert_eq!(QUESTIONS[HANG_GUARD].key, "hang_guard");
        assert_eq!(QUESTIONS[HANG_GUARD].answers[GUARDED].name, "on");
        let mut c = tested();
        assert!(c.unguarded());
        c.answers[HANG_GUARD] = GUARDED;
        assert!(!c.unguarded());
        // A line of the player's own stands, also one that turns it off.
        assert!(!tested().with("LARP_MESH_DRAIN = all:32").unguarded());
        assert!(!tested().with("LARP_MESH_DRAIN = off").unguarded());
        // After a stop with "Light", "On" is offered.
        assert!(tested().with("hang_guard = light").unguarded());
    }

    #[test]
    fn the_hang_workaround_is_off_until_asked_for_and_is_kept() {
        assert_eq!(QUESTIONS[HANG_GUARD].key, "hang_guard");
        let drain = |c: &Choices| {
            let mut all = c.switches().into_iter();
            all.find(|(k, _)| *k == "LARP_MESH_DRAIN").map(|(_, v)| v)
        };
        assert_eq!(drain(&tested()), None);
        let on = tested().with("hang_guard = on\r\n");
        assert_eq!(drain(&on).as_deref(), Some("all:8"));
        assert_eq!(drain(&tested().with(&on.text())).as_deref(), Some("all:8"));
        // "Light" turns indexed mesh drawing off and sets no wait.
        let light = tested().with("hang_guard = light\r\n");
        assert_eq!(drain(&light), None);
        let indexed = |c: &Choices| {
            let mut all = c.switches().into_iter();
            all.find(|(k, _)| *k == "LARP_MESH_INDEXED").map(|(_, v)| v)
        };
        assert_eq!(indexed(&tested()), None);
        assert_eq!(indexed(&on), None);
        assert_eq!(indexed(&tested().with(&light.text())).as_deref(), Some("0"));
    }

    #[test]
    fn vsync_is_off_until_asked_for_and_is_kept() {
        assert_eq!(QUESTIONS[VSYNC].key, "vsync");
        let on = tested().with("vsync = on\r\n");
        assert!(tested().switches().iter().all(|(k, _)| *k != "LARP_VSYNC"));
        assert!(on.switches().contains(&("LARP_VSYNC", "1".to_owned())));
        assert_eq!(tested().with(&on.text()), on);
    }

    #[test]
    fn what_the_player_picks_in_the_game_comes_back_to_the_window() {
        let mut c = tested();
        c.follow("upscaler_mode", "performance");
        c.follow("upscaler", "xess");
        c.follow("frame_generation", "off");
        assert_eq!(QUESTIONS[0].answers[c.answers[0]].name, "low");
        assert_eq!(QUESTIONS[UPSCALER].answers[c.answers[UPSCALER]].name, "xess");
        assert_eq!(QUESTIONS[FRAMES].answers[c.answers[FRAMES]].name, "off");
        // Auto already stands for these, and nothing here stands for those.
        let mut c = tested();
        for (key, value) in [
            ("frame_generation", "2x"),
            ("frame_generator", "mvfg"),
            ("upscaler", "dlss"),
            ("upscaler_mode", "0.45"),
            ("upscaler_mode", "default"),
            ("motion_blur", "on"),
        ] {
            c.follow(key, value);
        }
        assert_eq!(c, tested());
    }

    #[test]
    fn a_6_gb_card_starts_with_the_tested_settings() {
        let c = tested();
        assert_eq!(c.size, (1664, 936));
        let switches: Vec<_> = c.switches();
        let switches: Vec<(&str, &str)> = switches.iter().map(|(k, v)| (*k, v.as_str())).collect();
        for wanted in [
            ("LARP_UPSCALER_SCALE", "0.8"),
            ("LARP_UPSCALER", "fsr"),
            ("LARP_FRAME_GENERATION", "2x"),
            ("LARP_SWAPCHAIN_BUFFERS", "4"),
            ("LARP_FRAME_GENERATOR", "mvfg"),
            ("LARP_TEXTURE_DETAIL", "1"),
            ("LARP_SKIP_SHADOW_MESH", "0"),
            ("LARP_CROWD_DENSITY", "0.45"),
            ("LARP_TRAFFIC_DENSITY", "0.45"),
            ("LARP_DISPLAY_MODE", "borderless"),
            ("LARP_SKIP_PIPELINES", ""),
            ("LARP_OWNED", "9PN4LLBR8RCH,9PLVSSH8849X"),
        ] {
            assert!(switches.contains(&wanted), "{wanted:?}");
        }
        assert_eq!(switches.len(), 12);
        // No target unless the player asks: it would lower their upscaling.
        assert_eq!(c.target(), None);
        assert_eq!(Choices::suggested(None, (1366, 768)), c);
    }

    #[test]
    fn add_ons_choose_which_durable_licences_the_launcher_grants() {
        assert_eq!(QUESTIONS[ADDONS].key, "addons");
        let owned = |c: &Choices| {
            c.switches()
                .into_iter()
                .filter(|(k, _)| *k == "LARP_OWNED")
                .map(|(_, v)| v)
                .collect::<Vec<_>>()
        };
        let mut c = tested();
        assert_eq!(owned(&c), ["9PN4LLBR8RCH,9PLVSSH8849X"]);
        c.answers[ADDONS] = 1;
        assert_eq!(owned(&c), ["9PN4LLBR8RCH"]);
        c.answers[ADDONS] = 2;
        assert_eq!(owned(&c), [""]);
        assert!(tested().with("addons = none\r\n").switches().contains(&("LARP_OWNED", String::new())));
        assert!(tested().with("addons = ultimate\r\n").text().contains("addons = ultimate"));
    }

    #[test]
    fn other_cards_and_screens_start_with_something_that_fits() {
        let small = Choices::suggested(Some(4.0), (1920, 1080));
        assert_eq!((small.size, small.answers[TEXTURES]), ((1280, 720), 2));
        let large = Choices::suggested(Some(8.0), (2560, 1440));
        assert_eq!((large.size, large.answers[TEXTURES]), ((1920, 1080), 0));
        assert_eq!(
            Choices::suggested(Some(6.0), (1920, 1200)).size,
            (1440, 900)
        );
        assert_eq!(
            Choices::suggested(Some(6.0), (3440, 1440)).size,
            (2560, 1080)
        );
        assert_eq!(QUESTIONS[TEXTURES].key, "textures");
    }

    #[test]
    fn every_resolution_is_offered_with_its_shape() {
        assert_eq!(sizes().len(), SIZES.len());
        assert!(sizes().contains(&(1920, 1080)) && sizes().contains(&(3440, 1440)));
        assert_eq!(shape((1920, 1080)), "16:9");
        assert_eq!(shape((2560, 1080)), "21:9");
        assert_eq!(shape((3440, 1440)), "21:9");
        assert_eq!(shape((1920, 1200)), "16:10");
        assert_eq!(shape((1280, 960)), "4:3");
        assert_eq!(shape((5120, 1440)), "32:9");
    }

    #[test]
    fn the_target_counts_what_is_shown_and_frame_generation_can_follow_it() {
        let mut c = tested();
        c.answers[TARGET] = 2; // 60
        assert_eq!(c.target(), Some(60));
        let s = c.switches();
        assert!(s.contains(&("LARP_TARGET_SHOWN", "60".to_owned())));
        assert!(s.contains(&("LARP_TARGET_FG", "auto".to_owned())));
        c.answers[TARGET] = 0; // off
        assert_eq!(c.target(), None);
        assert!(c.switches().iter().all(|(k, _)| !k.starts_with("LARP_TARGET")));
        c.answers[TARGET] = 4; // 120
        let s = c.switches();
        assert!(s.contains(&("LARP_TARGET_SHOWN", "120".to_owned())));
        assert!(s.contains(&("LARP_TARGET_FG", "auto".to_owned())));
        c.answers[FRAMES] = 0; // off: the frames drawn
        let s = c.switches();
        assert!(s.contains(&("LARP_TARGET_FPS", "120".to_owned())));
        assert!(s.iter().all(|(k, _)| *k != "LARP_TARGET_SHOWN" && *k != "LARP_TARGET_FG"));
        c.answers[FRAMES] = 2; // 3x, fixed
        assert!(c.switches().iter().all(|(k, _)| *k != "LARP_TARGET_FG"));
        c.answers[TARGET] = 1;
        c.refresh = 165;
        assert_eq!(c.target(), Some(165));
    }

    #[test]
    fn the_resolutions_have_the_shape_of_the_screen() {
        assert_eq!(
            shaped((1366, 768)),
            [
                (1280, 720),
                (1600, 900),
                (1664, 936),
                (1920, 1080),
                (2560, 1440),
                (3840, 2160)
            ]
        );
        assert_eq!(shaped((1920, 1200)).len(), 7);
        assert_eq!(shaped((1080, 1920)), shaped((1920, 1080)));
        assert_eq!(shaped((0, 0)), shaped((1920, 1080)));
    }

    #[test]
    fn the_file_gives_back_what_was_chosen() {
        let mut c = tested();
        c.game = PathBuf::from(r"D:\Games = mine\Böx [1]; x");
        c.size = (2560, 1440);
        c.answers = [3, 2, 0, 2, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1];
        c.declined_admin = true;
        c.extras = vec![
            ("LARP_FRAME_RATE".into(), "120".into()),
            ("LARP_A".into(), "b = c".into()),
        ];
        assert_eq!(tested().with(&c.text()), c);
        assert_eq!(tested().with(&format!("\u{feff}{}", c.text())), c);
        assert_eq!(tested().with(&tested().text()), tested());
    }

    #[test]
    fn auto_picks_xess_on_intel_and_fsr_elsewhere() {
        assert_eq!(QUESTIONS[UPSCALER].key, "upscaler");
        let upscaler = |c: &Choices| c.switches().into_iter().filter(|(k, _)| *k == "LARP_UPSCALER").map(|(_, v)| v).collect::<Vec<_>>();
        let mut c = tested();
        assert_eq!(upscaler(&c), ["fsr"]);
        c.intel = true;
        assert_eq!(upscaler(&c), ["xess"]);
        c.answers[UPSCALER] = 1;
        assert_eq!(upscaler(&c), ["fsr"]);
        c.intel = false;
        c.answers[UPSCALER] = 2;
        assert_eq!(upscaler(&c), ["xess"]);
    }

    #[test]
    fn the_frame_generator_is_the_players_choice_and_mvfg_unless_chosen() {
        assert_eq!(QUESTIONS[GENERATOR].key, "generator");
        let given = |c: &Choices| c.switches().into_iter().filter(|(k, _)| *k == "LARP_FRAME_GENERATOR").map(|(_, v)| v).collect::<Vec<_>>();
        assert_eq!(given(&tested()), ["mvfg"]);
        for name in ["mvfg", "xess", "fsr"] {
            assert_eq!(given(&tested().with(&format!("generator = {name}"))), [name]);
        }
        // An answers file from before the question existed.
        assert_eq!(given(&tested().with("frames = 2x")), ["mvfg"]);
    }

    #[test]
    fn potato_preset_sets_every_row_it_stands_for() {
        let mut c = tested();
        assert_eq!(
            c.apply_preset(Preset::Potato, Some(6.0), (1920, 1080), CpuTier::Avx2, 8),
            Preset::Potato
        );
        assert_eq!(c.preset, Preset::Potato);
        assert_eq!(c.size, (1280, 720));
        assert_eq!(c.target(), Some(60));
        let switches = c.switches();
        let switches: Vec<(&str, &str)> = switches.iter().map(|(k, v)| (*k, v.as_str())).collect();
        for wanted in [
            ("LARP_UPSCALER_SCALE", "0.333"),
            ("LARP_UPSCALER", "fsr"),
            ("LARP_FRAME_GENERATION", "2x"),
            ("LARP_SWAPCHAIN_BUFFERS", "4"),
            ("LARP_FRAME_GENERATOR", "mvfg"),
            ("LARP_TARGET_SHOWN", "60"),
            ("LARP_TARGET_FG", "auto"),
            ("LARP_TEXTURE_DETAIL", "2"),
            ("LARP_SKIP_SHADOW_MESH", "keep=1"),
            ("LARP_CROWD_DENSITY", "0.45"),
            ("LARP_TRAFFIC_DENSITY", "0.45"),
            ("LARP_SKIP_PIPELINES", ""),
        ] {
            assert!(switches.contains(&wanted), "{wanted:?}");
        }
        // Rows the presets do not name keep the player's choices.
        let mut c = tested().with("addons = none\r\nshare = on\r\nvsync = on\r\nhang_guard = light");
        c.apply_preset(Preset::Potato, Some(6.0), (1920, 1080), CpuTier::Avx2, 8);
        assert_eq!(c.answers[ADDONS], 2);
        assert!(c.shares());
        assert!(c.switches().contains(&("LARP_VSYNC", "1".to_owned())));
        assert!(c.switches().contains(&("LARP_MESH_INDEXED", "0".to_owned())));
    }

    #[test]
    fn auto_preset_picks_a_tier_for_this_pc() {
        let full = (2560, 1440);
        let auto = |card, cpu, cores| Choices::suggested_for(card, full, cpu, cores);
        let scale = |c: &Choices| {
            c.switches().into_iter().find(|(k, _)| *k == "LARP_UPSCALER_SCALE").map(|(_, v)| v)
        };
        let target = |c: &Choices| c.switches().into_iter().find(|(k, _)| *k == "LARP_TARGET_SHOWN").map(|(_, v)| v);

        let ultra = auto(Some(16.0), CpuTier::Avx2, 16);
        assert_eq!(ultra.preset, Preset::Auto);
        assert_eq!(ultra.size, (2560, 1440));
        assert_eq!(scale(&ultra).as_deref(), Some("0.8"));
        assert_eq!(target(&ultra).as_deref(), Some("60")); // "screen" with refresh 60 by default
        assert_eq!(ultra.answers[2], 4); // frames Auto
        assert_eq!(QUESTIONS[CROWDS].answers[ultra.answers[CROWDS]].name, "all");
        assert_eq!(QUESTIONS[TEXTURES].answers[ultra.answers[TEXTURES]].name, "high");

        let quality = auto(Some(8.0), CpuTier::Avx2, 8);
        assert_eq!(quality.preset, Preset::Auto);
        assert_eq!(quality.size, (1920, 1080));
        assert_eq!(scale(&quality).as_deref(), Some("0.8"));
        assert_eq!(QUESTIONS[TARGET].answers[quality.answers[TARGET]].name, "screen");

        let balanced = auto(Some(6.0), CpuTier::Avx2, 4);
        assert_eq!(balanced.size, (1664, 936)); // Balanced asks 1664x936; on a 2560x1440 screen picks that
        assert_eq!(scale(&balanced).as_deref(), Some("0.667"));
        assert_eq!(target(&balanced).as_deref(), Some("60"));
        assert_eq!(balanced.answers[SHADOWS], 0);

        let potato = auto(Some(4.0), CpuTier::Avx2, 8);
        assert_eq!(potato.size, (1280, 720));
        assert_eq!(scale(&potato).as_deref(), Some("0.333"));
        assert_eq!(QUESTIONS[UPSCALER].answers[potato.answers[UPSCALER]].name, "fsr");
        assert_eq!(QUESTIONS[SHADOWS].answers[potato.answers[SHADOWS]].name, "near");

        let low = auto(Some(6.0), CpuTier::Avx1, 4);
        assert_eq!(low.size, (1280, 720));
        assert_eq!(scale(&low).as_deref(), Some("0.5"));
        assert_eq!(QUESTIONS[UPSCALER].answers[low.answers[UPSCALER]].name, "auto");

        assert_eq!(auto(Some(8.0), CpuTier::PreAvx, 4).size, (1280, 720));
        assert_eq!(auto(Some(8.0), CpuTier::Core2, 4).size, (1280, 720));
        assert_eq!(auto(None, CpuTier::Avx2, 8).size, (1664, 936));
        // Ultra also needs enough threads for its crowds.
        assert_eq!(auto(Some(16.0), CpuTier::Avx2, 4).size, (1920, 1080));
    }

    #[test]
    fn a_chosen_preset_is_kept_in_the_file_and_a_changed_row_makes_it_custom() {
        let mut c = tested();
        c.apply_preset(Preset::Quality, Some(8.0), (1920, 1080), CpuTier::Avx2, 8);
        assert!(c.text().contains("preset = quality"));
        let back = tested().with(&c.text());
        assert_eq!(back.preset, Preset::Quality);
        assert_eq!(back.answers, c.answers);
        assert_eq!(back.size, c.size);
        assert_eq!(Preset::from_name("potato"), Some(Preset::Potato));
        assert_eq!(Preset::from_name("nonsense"), None);
        assert_eq!(tested().with("preset = nonsense").preset, Preset::Custom);

        // A value from F10 that changes a row makes it Custom; one Auto already stands for keeps it.
        let mut c = tested();
        c.apply_preset(Preset::Balanced, Some(6.0), (1920, 1080), CpuTier::Avx2, 4);
        c.follow("upscaler", "fsr");
        assert_eq!(c.preset, Preset::Balanced);
        c.follow("upscaler_mode", "performance");
        assert_eq!(c.preset, Preset::Custom);
        assert_eq!(QUESTIONS[0].answers[c.answers[0]].name, "low");
    }

    #[test]
    fn presets_follow_the_screens_shape_and_never_ask_for_more_than_the_screen() {
        let mut c = tested();
        c.apply_preset(Preset::Balanced, Some(6.0), (1920, 1200), CpuTier::Avx2, 4);
        assert_eq!(c.size, (1440, 900));
        c.apply_preset(Preset::Quality, Some(8.0), (1366, 768), CpuTier::Avx2, 8);
        assert_eq!(c.size, (1280, 720));
        c.apply_preset(Preset::Ultra, Some(16.0), (3440, 1440), CpuTier::Avx2, 16);
        assert_eq!(c.size, (2560, 1080));
        c.apply_preset(Preset::Ultra, Some(16.0), (1920, 1080), CpuTier::Avx2, 16);
        assert_eq!(c.size, (1920, 1080));
        // An ultrawide screen has no small 21:9 mode: Potato takes a 16:9 mode with bars
        // instead of jumping up to 2560x1080.
        for (preset, expected) in [
            (Preset::Potato, (1280, 720)),
            (Preset::Low, (1280, 720)),
            (Preset::Balanced, (1664, 936)),
        ] {
            c.apply_preset(preset, Some(6.0), (3440, 1440), CpuTier::Avx2, 8);
            assert_eq!(c.size, expected, "{preset:?} on 3440x1440");
        }
        c.apply_preset(Preset::Quality, Some(8.0), (3440, 1440), CpuTier::Avx2, 8);
        assert_eq!(c.size, (1920, 1080));
    }

    #[test]
    fn presets_have_unique_names_and_labels() {
        for (i, p) in Preset::OFFERED.iter().enumerate() {
            assert_eq!(p.index(), i);
            assert_eq!(Preset::from_index(i), *p);
            assert_eq!(Preset::from_name(p.name()), Some(*p));
            assert!(Preset::OFFERED[..i].iter().all(|o| o.name() != p.name() && o.label() != p.label()));
        }
        assert_eq!(Preset::from_index(99), Preset::Custom);
    }

    #[test]
    fn nonsense_in_the_file_changes_nothing() {
        let text = "quality = superb\nresolution = 1366x768\nresolution=\nscreen\n=\nLARP\n[x]\n# quality = low\né = 1";
        assert_eq!(tested().with(text), tested());
    }

    #[test]
    fn names_are_unique() {
        for (i, q) in QUESTIONS.iter().enumerate() {
            assert!(QUESTIONS[..i].iter().all(|other| other.key != q.key));
            for (j, a) in q.answers.iter().enumerate() {
                assert!(q.answers[..j].iter().all(|other| other.name != a.name));
            }
        }
    }
}
