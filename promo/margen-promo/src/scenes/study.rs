use fframes::{FFramesContext, Frame, Svgr, svgr};

use crate::{canvas::*, timing::BEAT};

pub fn study<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let arrive = spring(frame, 0.0);
    let turn = hit(frame, 2.0);
    let answer = hit(frame, 4.0);
    let prompt_w = 1136.0 + 110.0 * answer;
    let prompt_x = (1920.0 - prompt_w) * 0.5;
    let prompt_y = 398.0 - 103.0 * answer;
    svgr!(<g font-family={FONT}>
        <defs><radialGradient id="study-light"><stop stop-color="#3d392d" /><stop offset="1" stop-color={DARK} /></radialGradient></defs>
        <ellipse cx="960" cy="603" rx="864" ry="473" fill="url(#study-light)" />
        {center(960, 194, 112, PAPER, "De apunte a tarjeta.")}
        <g opacity={1.0 - turn} transform={format!("translate(392 {})", 410.0 + 46.0 * (1.0 - arrive) - 31.0 * turn)}>
            <rect width="1136" height="254" rx="15" fill="#222220" stroke="#5c564c" stroke-width="1.7" />
            <text x="48" y="71" font-size="29" fill={SILVER}>"Study notes.md"</text>
            <path d="M48 98 H1088" stroke="#554f44" />
            <text x="48" y="159" font-size="34" fill={OLIVE} font-weight="700">"#flashcards"</text>
            <text x="48" y="215" font-size="34" fill={PAPER}>
                "What does FSRS stand for? " <tspan fill={ORANGE}>"::"</tspan> " Free Spaced Repetition Scheduler"
            </text>
        </g>
        <g transform={format!("translate({prompt_x} {})", prompt_y + 34.0 * (1.0 - turn))} opacity={turn * (1.0 - answer)}>
            {shot(ctx, "question.png", prompt_w, prompt_w * 516.0 / 1448.0, 13.0)}
        </g>
        <g transform={format!("translate({prompt_x} {prompt_y})")} opacity={answer}>
            {shot(ctx, "review.png", prompt_w, prompt_w * 513.0 / 1080.0, 13.0)}
        </g>
        <g opacity={reveal(frame, 0.4)}>
            {readout(960, 959, 34, SILVER, "Repaso rápido · Mazos · Repetición espaciada con FSRS")}
        </g>
    </g>)
}

pub fn exams<'a>(frame: &Frame, ctx: &FFramesContext<'a, '_>) -> Svgr<'a> {
    let settle = spring(frame, 0.0);
    let pan = glide(frame, 2.0 * BEAT);
    let y = 142.0 + 42.0 * (1.0 - settle) - 19.0 * pan;
    let x = 118.0 - 49.0 * (1.0 - settle) + 14.0 * pan;
    let w = 984.0 + 34.0 * pan;
    svgr!(<g>
        <defs><radialGradient id="exams-light"><stop stop-color="#ddd4c5" /><stop offset="1" stop-color={PAPER} /></radialGradient></defs>
        <ellipse cx="625" cy="593" rx="650" ry="514" fill="url(#exams-light)" />
        <g transform={format!("translate({x} {y})")}>
            {shot(ctx, "calendar-focus.png", w, w * 1510.0 / 1880.0, 16.0)}
        </g>
        {title(frame, 1213, 444, &["Llegá con", "un plan."], 116, DARK)}
        {lines(frame, 1217, 739, 0.40, &["Calendario y simulacros.", "Actividad y retención."], SOFT)}
    </g>)
}
