use fframes::{
    AudioMap, AudioTimestamp, AudioTrack, Duration, FFramesContext, FadeCurve, Frame, Scene,
    Scenes, Svgr, Video, include_media_dir, svgr,
};

mod canvas;
mod scenes;
mod timing;

use canvas::{DARK, PAPER};
use timing::{BEAT, BEAT_FRAMES, MUSIC_IN, MUSIC_RATE, SECTION_BEATS, TOTAL_BEATS};

include_media_dir!(pub struct MargenPromoMedia, "media");

pub const SOUNDTRACK: &str = "minimal-techno-01.mp3";

pub const WIDTH: usize = 1920;
pub const HEIGHT: usize = 1080;

#[derive(Debug)]
pub struct MargenPromoVideo([Chapter; SECTION_BEATS.len()]);

type Drawing = for<'a> fn(&Frame, &FFramesContext<'a, '_>) -> Svgr<'a>;

#[derive(Debug)]
struct Chapter {
    index: usize,
    name: &'static str,
    dark: bool,
    draw: Drawing,
}

impl Default for MargenPromoVideo {
    fn default() -> Self {
        use scenes::*;
        let chapters: [(_, _, Drawing); SECTION_BEATS.len()] = [
            ("Intro", true, intro),
            ("Editor", true, editor),
            ("Vault", false, vault),
            ("Links", true, links),
            ("Search", false, search),
            ("Workspace", false, workspace),
            ("Study", true, study),
            ("Exams", false, exams),
            ("Sync", true, sync),
            ("Web", false, web),
            ("Outro", true, outro),
        ];
        Self(std::array::from_fn(|index| {
            let (name, dark, draw) = chapters[index];
            Chapter {
                index,
                name,
                dark,
                draw,
            }
        }))
    }
}

impl Scene for Chapter {
    fn name(&self) -> &'static str {
        self.name
    }

    fn duration(&self) -> Duration<'_> {
        Duration::Frames(SECTION_BEATS[self.index] * BEAT_FRAMES)
    }

    fn render_frame<'a>(&'a self, frame: Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        let background = if self.dark { DARK } else { PAPER };
        svgr!(<g>
            <rect width={WIDTH} height={HEIGHT} fill={background} />
            {(self.draw)(&frame, ctx)}
        </g>)
    }
}

impl Video for MargenPromoVideo {
    const FPS: usize = timing::FPS;
    const WIDTH: usize = WIDTH;
    const HEIGHT: usize = HEIGHT;

    fn duration(&self) -> Duration<'_> {
        Duration::Auto
    }

    fn audio(&self) -> AudioMap<'_> {
        AudioMap::from([AudioTrack::new(
            SOUNDTRACK,
            AudioTimestamp::Second(0.0)..AudioTimestamp::Second(TOTAL_BEATS as f32 * BEAT),
        )
        .offset(MUSIC_IN)
        .rate(MUSIC_RATE)
        .normalize_lufs(-14.0)
        .fade_in(0.035)
        .fade_out(0.3)
        .fade_curve(FadeCurve::EqualPower)])
    }

    fn define_scenes(&self) -> Scenes<'_> {
        Scenes::from(
            self.0
                .iter()
                .map(|scene| scene as &dyn Scene)
                .collect::<Vec<_>>(),
        )
    }

    fn render_frame<'a>(&'a self, frame: Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
        svgr!(<svg xmlns="http://www.w3.org/2000/svg" width={WIDTH} height={HEIGHT}>
            {ctx.render_scenes(&frame)}
        </svg>)
    }
}
