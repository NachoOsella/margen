use std::sync::LazyLock;

use fframes::{
    AnimateRuntimeInput, FFramesContext, Frame, Svgr,
    animation::{AnimationRuntime, Easing},
    svgr,
};

use crate::timing::BEAT;

pub const PAPER: &str = "#f5f1e9";
pub const DARK: &str = "#151615";
pub const ORANGE: &str = "#ee955b";
pub const OLIVE: &str = "#aeb96d";
pub const SOFT: &str = "#504d46";
pub const SILVER: &str = "#c3bdb1";
pub const FONT: &str = "DM Sans";

static HIT: LazyLock<AnimationRuntime> =
    LazyLock::new(|| AnimationRuntime::new(BEAT * 0.55, &Easing::EaseOut));
static REVEAL: LazyLock<AnimationRuntime> =
    LazyLock::new(|| AnimationRuntime::new(0.53, &Easing::EaseOut));
static GLIDE: LazyLock<AnimationRuntime> =
    LazyLock::new(|| AnimationRuntime::new(0.69, &Easing::EaseInOut));
static SPRING: LazyLock<AnimationRuntime> = LazyLock::new(|| {
    AnimationRuntime::new(
        1.15,
        &Easing::Spring {
            mass: 1.0,
            stiffness: 195.0,
            damping: 22.0,
        },
    )
});

fn animate(frame: &Frame, start: f32, animation_runtime: &AnimationRuntime) -> f32 {
    frame.animate_runtime(AnimateRuntimeInput {
        on_second: start,
        from: 0.0,
        to: 1.0,
        animation_runtime,
    })
}

pub fn hit(frame: &Frame, beat: f32) -> f32 {
    animate(frame, beat * BEAT, &HIT)
}

pub fn reveal(frame: &Frame, start: f32) -> f32 {
    animate(frame, start, &REVEAL)
}
pub fn glide(frame: &Frame, start: f32) -> f32 {
    animate(frame, start, &GLIDE)
}
pub fn spring(frame: &Frame, start: f32) -> f32 {
    animate(frame, start, &SPRING)
}

pub fn title<'a>(
    frame: &Frame,
    x: i32,
    y: i32,
    lines: &[&'a str],
    size: i32,
    ink: &'a str,
) -> Svgr<'a> {
    let lines: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(i, &line)| {
            let p = reveal(frame, i as f32 * 0.095);
            let y = y + i as i32 * (size + 1);
            svgr!(<text x={x} y={y} opacity={0.35 + p * 0.65}
            transform={format!("translate(0 {})", (1.0 - p) * 23.0)}>{line}</text>)
        })
        .collect();
    svgr!(<g font-family={FONT} font-weight="700" font-size={size} letter-spacing="-3.5" fill={ink}>{lines}</g>)
}

pub fn lines<'a>(
    frame: &Frame,
    x: i32,
    y: i32,
    start: f32,
    copy: &[&'a str],
    ink: &'a str,
) -> Svgr<'a> {
    let lines: Vec<_> = copy.iter().enumerate().map(|(i, &line)| {
        let p = reveal(frame, start + 0.105 * i as f32);
        let y = y + i as i32 * 47;
        svgr!(<text x={x} y={y} opacity={p} transform={format!("translate({} 0)", (1.0 - p) * 19.0)}>{line}</text>)
    }).collect();
    svgr!(<g font-family={FONT} font-size="34" fill={ink}>{lines}</g>)
}

pub fn center<'a>(x: i32, y: i32, size: i32, ink: &'a str, text: &'a str) -> Svgr<'a> {
    svgr!(<text x={x} y={y} fill={ink} font-family={FONT} font-size={size} font-weight="700"
        letter-spacing="-3.5" text-anchor="middle">{text}</text>)
}

pub fn readout<'a>(x: i32, y: i32, size: i32, ink: &'a str, text: &'a str) -> Svgr<'a> {
    svgr!(<text x={x} y={y} fill={ink} font-family={FONT} font-size={size} text-anchor="middle">{text}</text>)
}

pub fn shot<'a>(ctx: &FFramesContext<'a, '_>, file: &str, w: f32, h: f32, radius: f32) -> Svgr<'a> {
    let Some(image) = ctx.get_image(file) else {
        return Svgr::empty();
    };
    let id = format!("capture-{file}");
    svgr!(<g>
        <defs><clipPath id={id.clone()}><rect width={w} height={h} rx={radius} /></clipPath></defs>
        <rect x="-12" y="-1" width={w + 24.0} height={h + 28.0} rx={radius + 12.0} fill="#100f0e" opacity="0.035" />
        <rect x="-5" y="3" width={w + 10.0} height={h + 15.0} rx={radius + 7.0} fill="#100f0e" opacity="0.08" />
        <g clip-path={format!("url(#{id})")}>
            <image width={w} height={h} preserveAspectRatio="xMidYMid slice" href={image.href()} />
        </g>
        <rect width={w} height={h} rx={radius} fill="none" stroke="#8c8375" stroke-opacity="0.56" stroke-width="1.5" />
    </g>)
}

pub fn file<'a>(name: &'a str, plain: bool) -> Svgr<'a> {
    let path = "M0 28 Q0 0 28 0 H218 L302 84 V352 Q302 380 274 380 H28 Q0 380 0 352 Z";
    let fill = if plain { "#ded6c8" } else { "#fcf9f2" };
    svgr!(<g font-family={FONT}>
        <path d={path} fill="#1d1b18" opacity="0.12" transform="translate(0 11)" />
        <path d={path} fill={fill} stroke="#d0c7b8" stroke-width="1.5" />
        <path d="M218 1 L301 84 H246 Q218 84 218 56 Z" fill="#dbd2c4" />
        <text x="34" y="303" fill={DARK} font-size="37" font-weight="700">{name}</text>
        <text x="35" y="345" fill={SOFT} font-size="27">"Markdown"</text>
        <path d="M37 167 H172 M37 194 H198 M37 221 H148" fill="none" stroke="#a29a8a" stroke-width="3" stroke-linecap="round" />
        <path d="M37 140 H139" stroke="#b66338" stroke-width="4" stroke-linecap="round" />
    </g>)
}

pub fn mark<'a>(ctx: &FFramesContext<'a, '_>, x: i32, y: i32, size: i32) -> Svgr<'a> {
    let Some(image) = ctx.get_image("mark.png") else {
        return Svgr::empty();
    };
    svgr!(<g transform={format!("translate({x} {y})")}>
        <defs><clipPath id="logo-mask"><rect width={size} height={size} rx={size / 4} /></clipPath></defs>
        <g clip-path="url(#logo-mask)"><image width={size} height={size} href={image.href()} /></g>
        <rect width={size} height={size} rx={size / 4} fill="none" stroke="#736657" stroke-width="1.5" />
    </g>)
}
