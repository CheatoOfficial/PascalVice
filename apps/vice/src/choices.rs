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
        hint: "Adds pictures between the real ones: smoother, and the game reacts a little later. 3x and 4x need Frame generator XeSS on an Intel Arc card; MVFG, FSR and XeSS on NVIDIA/AMD run 2x. Auto starts at 2x. (The DLSS frame generator is not part of this build.)",
        answers: &[
            answer("off", "Off", &[("LARP_FRAME_GENERATION", "off")]),
            answer("2x", "2x", &[("LARP_FRAME_GENERATION", "2x"), ("LARP_SWAPCHAIN_BUFFERS", "4")]),
            answer(
                "3x (RTX 40/50)",
                "3x (Intel Arc XeSS)",
                &[("LARP_FRAME_GENERATION", "3x"), ("LARP_SWAPCHAIN_BUFFERS", "4")],
            ),
            answer(
                "4x (RTX 40/50)",
                "4x (Intel Arc XeSS)",
                &[("LARP_FRAME_GENERATION", "4x"), ("LARP_SWAPCHAIN_BUFFERS", "4")],
            ),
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
        hint: "What draws the added pictures. MVFG is this build's own and runs at 2x. XeSS (Intel) runs at 2x on NVIDIA and AMD cards; 3x and 4x with it need Intel Arc. FSR (AMD) runs at 2x on any card. Auto: MVFG.",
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
#[cfg(test)]
const ADDONS: usize = 10;
/// Where [`QUESTIONS`] keeps the survey answer.
pub const SHARE: usize = 11;
/// Where [`QUESTIONS`] keeps the hang workaround, and its answer "on".
pub const HANG_GUARD: usize = 12;
pub const GUARDED: usize = 1;
#[cfg(test)]
const VSYNC: usize = 13;
const UPSCALER: usize = 1;
pub const FRAMES: usize = 2;
pub const GENERATOR: usize = 3;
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
    /// For each of [`QUESTIONS`], which of its answers.
    pub answers: [usize; QUESTIONS.len()],
    /// The one request for administrator rights was turned down.
    pub declined_admin: bool,
    /// Engine switches the player added to `vice.ini`, in its order.
    pub extras: Vec<(String, String)>,
    /// The graphics card is Intel's: Auto picks XeSS; not kept in the file.
    pub intel: bool,
    /// The graphics card is an Intel Arc: XeSS frame generation can run 3x
    /// and 4x on it; not kept in the file.
    pub arc: bool,
}

impl Choices {
    /// What the window starts with: the settings tested on a 6 GB card, with
    /// lighter or heavier textures and resolution for cards of another size.
    pub fn suggested(card_gib: Option<f64>, screen: Size) -> Self {
        let (textures, pixels) = match card_gib {
            Some(g) if g < 4.5 => (2, 1280 * 720),
            Some(g) if g >= 24.0 => (0, 3840 * 2160),
            Some(g) if g >= 12.0 => (0, 2560 * 1440),
            Some(g) if g > 7.5 => (0, 1920 * 1080),
            _ => (1, 1664 * 936),
        };
        // High-end buckets never ask for more pixels than the screen offers.
        let screen_pixels = screen.0.saturating_mul(screen.1).max(1);
        let pixels = if pixels > 1920 * 1080 {
            pixels.min(screen_pixels)
        } else {
            pixels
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
            answers,
            declined_admin: false,
            extras: Vec::new(),
            intel: false,
            arc: false,
        }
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

    /// The highest frame-generation multiplier the chosen frame generator
    /// reaches on this PC (2x, or 4x with XeSS on an Intel Arc card), and its
    /// name for warnings.
    fn frame_generation_most(&self) -> (u32, &'static str) {
        match QUESTIONS[GENERATOR].answers[self.answers[GENERATOR]].name {
            "xess" if self.arc => (4, "XeSS on Intel Arc"),
            "xess" => (2, "XeSS on NVIDIA and AMD"),
            "fsr" => (2, "FSR"),
            _ => (2, "MVFG"),
        }
    }

    /// A warning for the line under the questions when Frame generation asks
    /// for more than the chosen Frame generator runs at on this PC; empty
    /// when the choice fits.
    pub fn frame_generation_warning(&self) -> String {
        let asked = match QUESTIONS[FRAMES].answers[self.answers[FRAMES]].name {
            "3x (RTX 40/50)" => 3,
            "4x (RTX 40/50)" => 4,
            _ => return String::new(),
        };
        let (most, generator) = self.frame_generation_most();
        if asked <= most {
            return String::new();
        }
        let reason = match generator {
            "MVFG" => "MVFG tops out at 2x.",
            "FSR" => "FSR runs at 2x only.",
            _ => "XeSS frame generation runs at 2x on NVIDIA and AMD cards.",
        };
        format!(
            "Frame generation {asked}x will run at 2x here: {reason} 3x and 4x need Frame generator XeSS on an Intel Arc card."
        )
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
        for (question, answer) in QUESTIONS.iter().zip(&mut self.answers) {
            if let Some(found) = question.answers.iter().position(stands) {
                *answer = found;
            }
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
    fn frame_generation_warns_when_the_generator_caps_it_at_2x() {
        assert!(QUESTIONS[FRAMES].answers[2].text.contains("Intel Arc XeSS"));
        assert!(QUESTIONS[FRAMES].answers[3].text.contains("Intel Arc XeSS"));
        let mut c = tested();
        assert_eq!(c.frame_generation_warning(), "");
        c.answers[FRAMES] = 2; // 3x
        let warning = c.frame_generation_warning();
        assert!(warning.contains("3x will run at 2x"), "{warning}");
        assert!(warning.contains("MVFG"), "{warning}");
        c.answers[GENERATOR] = 2; // XeSS, but not on an Intel Arc card
        assert!(c.frame_generation_warning().contains("NVIDIA and AMD"));
        c.arc = true; // XeSS on Intel Arc: 3x and 4x fit
        assert_eq!(c.frame_generation_warning(), "");
        c.answers[FRAMES] = 3; // 4x
        assert_eq!(c.frame_generation_warning(), "");
        c.answers[GENERATOR] = 1; // MVFG still tops out at 2x on an Arc card
        assert!(c.frame_generation_warning().contains("MVFG"));
        c.answers[GENERATOR] = 3; // FSR runs at 2x only
        assert!(c.frame_generation_warning().contains("FSR"));
        c.arc = false;
        assert!(c.frame_generation_warning().contains("4x will run at 2x"));
        c.answers[FRAMES] = 1; // 2x and Off never warn
        assert_eq!(c.frame_generation_warning(), "");
        c.answers[FRAMES] = 0;
        assert_eq!(c.frame_generation_warning(), "");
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

    #[test]
    fn high_vram_cards_start_at_1440p_or_2160p_within_the_screen() {
        for (card, screen, want) in [
            (Some(11.5), (2560, 1440), (1920, 1080)),
            (Some(12.0), (2560, 1440), (2560, 1440)),
            (Some(16.0), (3840, 2160), (2560, 1440)),
            (Some(24.0), (3840, 2160), (3840, 2160)),
            (Some(32.0), (3840, 2160), (3840, 2160)),
            (Some(32.0), (2560, 1440), (2560, 1440)),
            (Some(32.0), (1920, 1080), (1920, 1080)),
            (Some(32.0), (3440, 1440), (3440, 1440)),
            (Some(24.0), (1366, 768), (1280, 720)),
        ] {
            let c = Choices::suggested(card, screen);
            assert_eq!((c.size, c.answers[TEXTURES]), (want, 0), "{card:?} on {screen:?}");
        }
    }
}
