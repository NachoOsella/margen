#[cfg(all(
    feature = "dynamic-linking",
    any(target_os = "macos", target_os = "linux"),
    not(target_feature = "crt-static"),
))]
use fframes_dylib as _;

use std::{path::Path, process::ExitCode};

use fframes::{
    CombinedMediaProvider, EncoderOptions, MediaDirectory, RenderOptions, StaticMediaProvider, cli,
};
use fframes_skia_renderer::{SkiaFFramesRenderer, SkiaPipelineConfig, vulkan::SkiaVulkanCtx};
use margen_promo::{HEIGHT, MargenPromoMedia, MargenPromoVideo, SOUNDTRACK, WIDTH};

fn main() -> ExitCode {
    let music_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("media/music");
    if !music_path.join(SOUNDTRACK).is_file() {
        eprintln!(
            "Missing soundtrack. See the README to download {SOUNDTRACK} into {}.",
            music_path.display()
        );
        return ExitCode::FAILURE;
    }
    let images = MargenPromoMedia::prepare().expect("load promo artwork");
    let music_dir = MediaDirectory::read_folder(&music_path).expect("open soundtrack folder");
    let music = music_dir.process_media_source().expect("load soundtrack");
    let media = CombinedMediaProvider::from([&images as &dyn fframes::MediaProvider, &music]);
    let video = MargenPromoVideo::default();
    let gpu = SkiaVulkanCtx::new(WIDTH, HEIGHT).expect("create Vulkan context");
    let renderer = SkiaFFramesRenderer::new_vulkan(&gpu, SkiaPipelineConfig::default())
        .expect("create Skia renderer");

    cli::new(
        &video,
        RenderOptions {
            media: Some(&media),
            default_font: "DM Sans",
            video_encoder_options: EncoderOptions {
                preferred_encoder: Some("libx264"),
                codec_params: Some(&[("crf", "17"), ("preset", "medium"), ("tune", "animation")]),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .backend(renderer)
    .preview(fframes_native_player::cli_preview)
    .run()
}
