# Margen promo

A 30-second Spanish product spot at 1920×1080 and 30 fps. This standalone Rust crate uses [fframes](https://github.com/dmtrKovalenko/fframes) and Skia with Vulkan. Its dependencies are separate from the Margen application workspace.

## Preview and export

Run from `promo/margen-promo`. Install a Vulkan driver and the [fframes build prerequisites](https://github.com/dmtrKovalenko/fframes#installation) first.

```sh
cargo run --release --locked -- preview 0s
cargo run --release --locked -- inspect --fail-on warning --pops
cargo run --release --locked -- audio analyze
mkdir -p ../../dist
cargo run --release --locked -- render -o ../../dist/margen-promo-sincro.mp4
```

If the prebuilt FFmpeg fails to link against the installed x264, set `FFMPEG_FORCE_BUILD=1` on the first build in a fresh Cargo target directory. This builds FFmpeg against the system headers and libraries.

## Edit

Scene composition is in `src/scenes/`. `src/timing.rs` sets the frame count of every section from the 120 BPM beat grid. The desktop and mobile captures in `media/` use the synthetic sample vault. They come from [existing screenshots](../../docs/screenshots/) and the desktop app's headless scenes. The DM Sans license is in [licenses/](licenses/DM-Sans-OFL.txt).

## Soundtrack

[Minimal Techno 01](https://mixkit.co/free-stock-music/techno/#:~:text=Minimal%20Techno%2001) by Alejandro Magaña (A. M.) uses the [Mixkit Stock Music Free License](https://mixkit.co/license/modal/musicFree/). The license covers online ads and social posts. It does not cover TV or radio broadcasts. The source MP3 is not tracked or embedded in the executable.

Before previewing or exporting, download the track from Mixkit into the local media directory:

```sh
mkdir -p media/music
curl -fL https://assets.mixkit.co/music/162/162.mp3 -o media/music/minimal-techno-01.mp3
```

The edit starts on the downbeat at 1:33.750 in the source. fframes plays the excerpt at 120 BPM and leaves the original ending under the closing slate. The main cues are the editor's reading view at 4.0 s, the study question and answer at 15.0 and 16.0 s, the mobile screens at 24.0 s, and the closing logo at 26.0 s. The bass drops out at 28.0 s; the demo URL stays on screen until 30.0 s.
