//! A small typesetter for common chat formulas. No TeX engine or document commands.
use gpui::{Div, div, prelude::*, px, rgb};

pub(super) enum Atom {
    Text(String),
    Fraction(Vec<Atom>, Vec<Atom>),
    Root(Vec<Atom>),
    Script(bool, Vec<Atom>),
}

fn symbol(command: &str) -> Option<&'static str> {
    Some(match command {
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ", "epsilon" => "ϵ", "varepsilon" => "ε",
        "zeta" => "ζ", "eta" => "η", "theta" => "θ", "iota" => "ι", "kappa" => "κ", "lambda" => "λ", "mu" => "μ",
        "nu" => "ν", "xi" => "ξ", "pi" => "π", "rho" => "ρ", "sigma" => "σ", "tau" => "τ", "upsilon" => "υ",
        "phi" => "ϕ", "varphi" => "φ", "chi" => "χ", "psi" => "ψ", "omega" => "ω",
        "Gamma" => "Γ", "Delta" => "Δ", "Theta" => "Θ", "Lambda" => "Λ", "Xi" => "Ξ", "Pi" => "Π",
        "Sigma" => "Σ", "Phi" => "Φ", "Psi" => "Ψ", "Omega" => "Ω", "infty" => "∞", "partial" => "∂", "nabla" => "∇",
        "sum" => "∑", "prod" => "∏", "int" => "∫", "iint" => "∬", "oint" => "∮", "pm" => "±", "mp" => "∓",
        "times" => "×", "cdot" => "⋅", "div" => "÷", "leq" | "le" => "≤", "geq" | "ge" => "≥", "neq" | "ne" => "≠",
        "approx" => "≈", "equiv" => "≡", "propto" => "∝", "sim" => "∼", "in" => "∈", "notin" => "∉", "subset" => "⊂",
        "subseteq" => "⊆", "cap" => "∩", "cup" => "∪", "forall" => "∀", "exists" => "∃", "emptyset" => "∅",
        "to" | "rightarrow" => "→", "Rightarrow" => "⇒", "leftarrow" => "←", "leftrightarrow" => "↔", "iff" => "⇔",
        "cdots" => "⋯", "ldots" | "dots" => "…", "langle" => "⟨", "rangle" => "⟩", "vert" => "|", "Vert" => "‖",
        "quad" => "\u{2003}", "qquad" => "\u{2003}\u{2003}", "," | ";" | ":" | " " => "\u{2009}",
        "left" | "right" | "!" | "displaystyle" | "limits" => "", "{" => "{", "}" => "}", "%" => "%", "_" => "_",
        _ => return None,
    })
}

fn token(source: &mut &str) -> Option<char> {
    let c = source.chars().next()?;
    *source = &source[c.len_utf8()..];
    Some(c)
}

fn argument(source: &mut &str) -> Option<Vec<Atom>> {
    *source = source.trim_start();
    if let Some(inner) = source.strip_prefix('{') {
        *source = inner;
        sequence(source, true)
    } else { Some(vec![atom(source)?]) }
}

fn atom(source: &mut &str) -> Option<Atom> {
    let c = token(source)?;
    Some(match c {
        '^' | '_' => Atom::Script(c == '^', argument(source)?),
        '\\' => {
            let n = source.bytes().take_while(u8::is_ascii_alphabetic).count();
            let n = if n == 0 { source.chars().next()?.len_utf8() } else { n };
            let (name, tail) = source.split_at(n);
            *source = tail;
            match name {
                "frac" | "dfrac" | "tfrac" => Atom::Fraction(argument(source)?, argument(source)?),
                "sqrt" if !source.starts_with('[') => Atom::Root(argument(source)?),
                "text" | "mathrm" | "mathbf" | "mathit" | "operatorname" => Atom::Text(linear(&argument(source)?)),
                "sin" | "cos" | "tan" | "log" | "ln" | "exp" | "lim" | "min" | "max" | "det" => Atom::Text(name.to_owned()),
                _ => Atom::Text(symbol(name)?.into()),
            }
        }
        _ => Atom::Text(c.to_string()),
    })
}

fn sequence(source: &mut &str, grouped: bool) -> Option<Vec<Atom>> {
    let mut atoms = Vec::new();
    let mut text = String::new();
    while !source.is_empty() {
        if source.starts_with('}') {
            if !grouped { return None; }
            token(source);
            if !text.is_empty() { atoms.push(Atom::Text(text)); }
            return Some(atoms);
        }
        if source.starts_with('{') {
            if !text.is_empty() { atoms.push(Atom::Text(std::mem::take(&mut text))); }
            atoms.extend(argument(source)?);
        } else if source.starts_with(['\\', '^', '_']) {
            match atom(source)? {
                Atom::Text(t) => text.push_str(&t),
                part => {
                    if !text.is_empty() { atoms.push(Atom::Text(std::mem::take(&mut text))); }
                    atoms.push(part);
                }
            }
        } else { text.push(token(source)?); }
    }
    if !text.is_empty() { atoms.push(Atom::Text(text)); }
    (!grouped).then_some(atoms)
}

pub(super) fn parse(mut source: &str) -> Option<Vec<Atom>> {
    if source.trim().is_empty() { return None; }
    sequence(&mut source, false)
}

fn grouped(value: String) -> String {
    if value.contains(['+', '-', '−', '=', '/', ' ']) { format!("({value})") } else { value }
}

pub(super) fn linear(atoms: &[Atom]) -> String {
    let mut text = String::new();
    for atom in atoms {
        match atom {
            Atom::Text(t) => text.push_str(t),
            Atom::Root(inner) => text.push_str(&format!("√{}", grouped(linear(inner)))),
            Atom::Fraction(a, b) => text.push_str(&format!("{}⁄{}", grouped(linear(a)), grouped(linear(b)))),
            Atom::Script(above, inner) => {
                let (plain, script) = if *above { ("0123456789+-=()in", "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁱⁿ") }
                    else { ("0123456789+-=()aehijklmnoprstuvx", "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓ") };
                let value = linear(inner);
                let mapped: Option<String> = value.chars().map(|c| script.chars().nth(plain.find(c)?)).collect();
                if let Some(s) = mapped { text.push_str(&s); }
                else { text.push(if *above { '^' } else { '_' }); text.push_str(&grouped(value)); }
            }
        }
    }
    text
}

pub(super) fn layout(atoms: &[Atom], size: f32, ink: u32) -> Div {
    let small = (size * 0.76).max(12.);
    div().flex().items_center().flex_none().text_size(px(size)).line_height(px(size * 1.35))
        .children(atoms.iter().map(|a| match a {
            Atom::Text(t) => div().flex_none().child(t.clone()),
            Atom::Fraction(a, b) => div().flex_none().flex().flex_col().items_center().mx(px(3.))
                .child(layout(a, small, ink).px_1()).child(div().w_full().h(px(1.)).bg(rgb(ink)))
                .child(layout(b, small, ink).px_1()),
            Atom::Root(inner) => div().flex_none().flex().items_center().child("√")
                .child(layout(inner, size, ink).border_t_1().border_color(rgb(ink))),
            Atom::Script(above, inner) => layout(inner, small, ink)
                .when(*above, |d| d.pb(px(size * 0.6))).when(!*above, |d| d.pt(px(size * 0.6))),
        }))
}
