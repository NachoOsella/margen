use fframes::{FFramesContext, Frame, Svgr, svgr};

use crate::{canvas::*, timing::BEAT};

pub fn intro<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let float = glide(frame, BEAT);
    let cut = glide(frame, 2.5 * BEAT);
    let w = 1280.0 + 142.0 * cut;
    let x = (1920.0 - w) * 0.5;
    let y = 700.0 - 103.0 * float - 212.0 * cut;
    let say = hit(frame, 0.0);
    let scene = shot(ctx, "live.png", w, w * 0.625, 19.0);
    svgr!(<g>
        <defs>
            <radialGradient id="intro-light"><stop stop-color="#453127" /><stop offset="1" stop-color={DARK} /></radialGradient>
        </defs>
        <ellipse cx="960" cy="782" rx="950" ry="645" fill="url(#intro-light)" opacity={1.0 - cut} />
        <g transform={format!("translate(0 {})", 24.0 * (1.0 - say) - 36.0 * cut)} opacity={1.0 - cut}>
            {mark(ctx, 876, 128, 54)}
            <text x="944" y="164" font-family={FONT} font-size="34" font-weight="700" fill={PAPER}>"Margen"</text>
            {center(960, 371, 142, PAPER, "Tus notas son tuyas.")}
            {readout(960, 461, 43, SILVER, "Escribí y estudiá en Markdown.")}
        </g>
        <g transform={format!("translate({x} {y})")}>{scene}</g>
    </g>)
}

pub fn sync<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let p = spring(frame, 0.0);
    let connect = hit(frame, 2.0);
    let y = 350.0 + 58.0 * (1.0 - p);
    svgr!(<g>
        <defs>
            <radialGradient id="sync-light"><stop stop-color="#39342b" /><stop offset="1" stop-color={DARK} /></radialGradient>
        </defs>
        <ellipse cx="960" cy="580" rx="821" ry="495" fill="url(#sync-light)" />
        <g opacity={0.53 + 0.47 * reveal(frame, 0.0)}>
            {center(960, 209, 103, PAPER, "Local, con GitHub si querés.")}
            {readout(960, 281, 37, SILVER, "Sincronización privada · Historial · Copias de conflicto")}
        </g>
        <g transform={format!("translate(585 {y})")}>{shot(ctx, "sync-dialog.png", 750.0, 369.6, 12.0)}</g>
        <g opacity={connect.clamp(0.0, 1.0)} transform={format!("translate(0 {})", 31.0 * (1.0 - connect))}>
            {readout(960, 842, 32, PAPER, "Escribí incluso sin conexión.")}
        </g>
    </g>)
}

pub fn web<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let land = spring(frame, 0.0);
    let fan = spring(frame, 4.0 * BEAT).clamp(0.0, 1.0);
    let settle = glide(frame, 6.0 * BEAT);
    let devices = [
        ("mobile-outline.png", 1107.0, 198.0, 299.0, -11.0),
        ("mobile-search.png", 1481.0, 222.0, 274.0, 6.0),
        ("mobile-reader.png", 1210.0, 133.0, 350.0, -1.0),
    ];
    let phones: Vec<_> = devices.into_iter().enumerate().map(|(i, (name, x, y, w, angle))| {
        let h = w * 1620.0 / 824.0;
        let show = if i == 2 { 1.0 } else { fan };
        let x = 1228.0 + (x - 1228.0) * (0.38 + show * 0.62) + 40.0 * (1.0 - land) - settle * 12.0;
        let y = y + (1.0 - land) * 82.0;
        let screen = shot(ctx, name, w, h, 31.0);
        svgr!(<g opacity={show}
            transform={format!("translate({x} {y}) rotate({} {} {})", angle * show, w / 2.0, h / 2.0)}>
            <rect x="-8" y="-8" width={w + 16.0} height={h + 16.0} rx="39" fill="#211f1c" stroke="#5a554d" stroke-width="2" />
            {screen}
        </g>)
    }).collect();
    svgr!(<g>
        <defs><linearGradient id="web-light" x1="0" y1="0" x2="1" y2="1">
            <stop stop-color={PAPER} /><stop offset="1" stop-color="#ded4c5" />
        </linearGradient></defs>
        <rect width="1920" height="1080" fill="url(#web-light)" />
        {phones}
        {title(frame, 150, 403, &["El mismo vault,", "en el móvil."], 113, DARK)}
        {lines(frame, 160, 667, 0.5, &["Leé y buscá en la demo web.", "Conectá tu vault para editar y repasar."], SOFT)}
    </g>)
}

pub fn outro<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let land = spring(frame, 0.0);
    let action = hit(frame, 2.0);
    let link = hit(frame, 3.0);
    let open_source = reveal(frame, 4.0 * BEAT);
    svgr!(<g>
        <g transform={format!("translate(0 {})", 40.0 * (1.0 - land))}>
            {mark(ctx, 902, 245, 116)}
            {center(960, 562, 189, PAPER, "Margen")}
        </g>
        <g opacity={action} transform={format!("translate(0 {})", 20.0 * (1.0 - action))}>
            {readout(960, 662, 43, PAPER, "Probá la demo web")}
        </g>
        <g opacity={link} transform={format!("translate(0 {})", 16.0 * (1.0 - link))}>
            {readout(960, 724, 32, ORANGE, "nachoosella.github.io/margen")}
        </g>
        <g opacity={open_source}>{readout(960, 924, 27, SILVER, "Código abierto")}</g>
    </g>)
}
