use fframes::{FFramesContext, Frame, Svgr, svgr};

use crate::{canvas::*, timing::BEAT};

pub fn editor<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let dolly = glide(frame, 0.0);
    let source = hit(frame, 2.0);
    let reading = hit(frame, 4.0);
    let header = hit(frame, 0.0);
    let w = 1422.0 + 178.0 * dolly + 24.0 * reading;
    let x = (1920.0 - w) * 0.5;
    let y = 385.0 - 87.0 * dolly;
    let shots: Vec<_> = [
        ("live.png", 1.0),
        ("source.png", source),
        ("reading.png", reading),
    ]
    .into_iter()
    .filter(|(_, opacity)| *opacity > 0.0)
    .map(|(name, opacity)| svgr!(<g opacity={opacity}>{shot(ctx, name, w, w * 0.625, 19.0)}</g>))
    .collect();
    let modes: Vec<_> = [
        (156, "Live Preview", 1.0 - source),
        (347, "Markdown fuente", source - reading),
        (596, "Lectura", reading),
    ]
    .into_iter()
    .map(
        |(x, mode, active)| svgr!(<text x={x} y="255" opacity={0.53 + 0.47 * active}>{mode}</text>),
    )
    .collect();
    let tab_x = 158.0 + 190.0 * source + 248.0 * reading;
    svgr!(<g font-family={FONT}>
        <g opacity={header} transform={format!("translate(0 {})", (1.0 - header) * 26.0)}>
            {center(960, 172, 104, PAPER, "Escribí en Markdown.")}
            <g fill={PAPER} font-size="29">{modes}</g>
            <circle cx={tab_x} cy="221" r="4" fill={ORANGE} />
            <text x="1758" y="255" text-anchor="end" font-size="31" fill={SILVER}>"Tablas, tareas, fórmulas, Mermaid y PDF"</text>
        </g>
        <g transform={format!("translate({x} {y})")}>{shots}</g>
    </g>)
}

pub fn vault<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let lift = spring(frame, 0.0);
    let drag = glide(frame, BEAT);
    let second_file = hit(frame, 2.0);
    let x = 1270.0 - 220.0 * drag;
    let y = 406.0 - 64.0 * lift - 52.0 * drag;
    svgr!(<g>
        <defs><linearGradient id="vault-light" x1="0" y1="0" x2="1" y2="1">
            <stop stop-color={PAPER} /><stop offset="1" stop-color="#ddd3c2" />
        </linearGradient></defs>
        <rect width="1920" height="1080" fill="url(#vault-light)" />
        <g transform={format!("translate(1380 {})", 143.0 + 49.0 * (1.0 - lift))}>
            {shot(ctx, "files.png", 342.0, 838.65, 14.0)}
        </g>
        <g transform={format!("translate({} {}) rotate(7 151 190)", x + 78.0 + 29.0 * second_file, y + 48.0)} opacity={second_file}>
            {file("clase.md", true)}
        </g>
        <g transform={format!("translate({x} {y}) rotate({} 151 190)", -7.0 * drag)}>
            {file("apuntes.md", false)}
        </g>
        {title(frame, 152, 446, &["Tus archivos", ".md."], 129, DARK)}
        {lines(frame, 158, 770, 0.35, &["Compatible con Obsidian.", "Renombrado seguro y papelera."], SOFT)}
    </g>)
}

pub fn links<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let p = glide(frame, 0.0);
    let focus = glide(frame, BEAT);
    let w = 1130.0 + focus * 80.0;
    let h = w * 1095.0 / 1292.0;
    let x = 807.0 - p * 33.0 - focus * 18.0;
    let y = 59.0 - 27.0 * focus;
    let graph_x = 544.0 * w / 1292.0;
    let graph_y = 603.0 * h / 1095.0;
    let pulse = hit(frame, 2.0);
    let halo = pulse * (1.0 - 0.75 * reveal(frame, 2.0 * BEAT + 0.11));
    svgr!(<g>
        <g transform={format!("translate({x} {y})")}>
            {shot(ctx, "graph.png", w, h, 17.0)}
            <circle cx={graph_x} cy={graph_y} r={23.0 + 26.0 * pulse} fill="none" stroke={OLIVE}
                stroke-width="2" opacity={halo} />
        </g>
        <defs><linearGradient id="graph-scrim">
            <stop stop-color={DARK} /><stop offset="0.63" stop-color={DARK} /><stop offset="1" stop-color={DARK} stop-opacity="0" />
        </linearGradient></defs>
        <rect width="1160" height="1080" fill="url(#graph-scrim)" />
        <g opacity={reveal(frame, 0.12)}>
            {title(frame, 152, 482, &["Conectá", "tus ideas."], 139, PAPER)}
            {lines(frame, 159, 790, 0.45, &["Wikilinks, backlinks y grafo.", "Etiquetas, propiedades y embeds."], SILVER)}
        </g>
    </g>)
}

fn command_palette<'a>(ctx: &FFramesContext<'a, '_>, rise: f32) -> Svgr<'a> {
    svgr!(<g transform={format!("translate(596 {})", 305.0 + rise)}>
        {shot(ctx, "commands.png", 728.0, 477.8, 12.0)}
    </g>)
}

pub fn search<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let open = spring(frame, 0.0);
    let palette = hit(frame, 2.0);
    let q = glide(frame, BEAT);
    let y = 305.0 + (1.0 - open) * 44.0;
    let hide = 1.0 - palette;
    svgr!(<g>
        <g opacity={1.0 - hit(frame, 3.4)}>
            {center(960, 203, 104, DARK, "Encontrá lo que buscás.")}
            <g opacity={reveal(frame, 0.35)}>
                {readout(960, 907, 38, SOFT, "Búsqueda global · Selector rápido · Comandos")}
            </g>
        </g>
        <g transform={format!("translate(368 {})", y + 72.0 * q - 18.0 * palette)} opacity={hide}>
            {shot(ctx, "switcher.png", 1184.0, 300.0, 15.0)}
        </g>
        <g opacity={palette}>{command_palette(ctx, 48.0 * hide)}</g>
    </g>)
}

pub fn workspace<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let open = glide(frame, 0.0);
    let focus = spring(frame, BEAT);
    let window_w = 728.0 + 214.0 * open;
    let x = 596.0 - 433.0 * open;
    let y = 305.0 - 34.0 * open;
    let window_alpha = hit(frame, 0.0);
    let overlay_x = 218.0 + 46.0 * focus;
    let overlay_y = 380.0 - 44.0 * focus;
    svgr!(<g>
        <defs><radialGradient id="workspace-light"><stop stop-color="#ddd2bf" /><stop offset="1" stop-color={PAPER} /></radialGradient></defs>
        <ellipse cx="659" cy="618" rx="664" ry="449" fill="url(#workspace-light)" opacity={window_alpha} />
        <g opacity={window_alpha} transform={format!("translate({x} {y}) rotate({} 450 293)", -4.0 * open)}>
            {shot(ctx, "live.png", window_w, window_w * 0.625, 17.0)}
        </g>
        <g opacity={0.92 * focus.clamp(0.0, 1.0)} transform={format!("translate({overlay_x} {overlay_y})")}>
            {shot(ctx, "themes-focus.png", 759.0, 484.0, 15.0)}
        </g>
        <g opacity={1.0 - window_alpha}>{command_palette(ctx, -28.0 * open)}</g>
        <g opacity={reveal(frame, 0.08)}>
            {title(frame, 1165, 433, &["A tu", "manera."], 128, DARK)}
            {lines(frame, 1170, 747, 0.41, &["Temas, fuentes, modo Zen y atajos.", "Paneles, notas diarias y plantillas."], SOFT)}
        </g>
    </g>)
}
