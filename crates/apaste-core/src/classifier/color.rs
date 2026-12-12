//! CSS color parser normalizing `#RGB`/`#RGBA`/`#RRGGBB`/`#RRGGBBAA`, `rgb`/`rgba`,
//! and `hsl`/`hsla` values into uppercase `#RRGGBB`.

/// Parse single-line CSS color values (`#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`,
/// `rgb(...)`, `rgba(...)`, `hsl(...)`, `hsla(...)`) into normalized uppercase `#RRGGBB`.
pub fn parse_color_hex(input: &str) -> Option<String> {
    if input.is_empty() || input.contains('\n') || input.contains('\r') {
        return None;
    }
    let s = input.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_rgb_fn(inner);
    }
    if let Some(inner) = lower
        .strip_prefix("hsl(")
        .or_else(|| lower.strip_prefix("hsla("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return parse_hsl_fn(inner);
    }
    None
}

fn parse_hex_color(hex: &str) -> Option<String> {
    let bytes = hex.as_bytes();
    if !bytes.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    match bytes.len() {
        3 | 4 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some(format!("#{r:02X}{g:02X}{b:02X}"))
        }
        6 | 8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(format!("#{r:02X}{g:02X}{b:02X}"))
        }
        _ => None,
    }
}

fn split_color_args(inner: &str) -> Option<(Vec<&str>, Option<&str>)> {
    let trimmed = inner.trim();
    if trimmed.contains(',') {
        let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        if parts.len() == 3 {
            Some((parts, None))
        } else if parts.len() == 4 {
            Some((parts[..3].to_vec(), Some(parts[3])))
        } else {
            None
        }
    } else if let Some((lhs, rhs)) = trimmed.split_once('/') {
        let parts: Vec<&str> = lhs.split_whitespace().collect();
        if parts.len() == 3 {
            Some((parts, Some(rhs.trim())))
        } else {
            None
        }
    } else {
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() == 3 {
            Some((parts, None))
        } else {
            None
        }
    }
}

fn validate_alpha(alpha: &str) -> bool {
    if let Some(pct) = alpha.strip_suffix('%') {
        pct.trim()
            .parse::<f64>()
            .ok()
            .is_some_and(|v| (0.0..=100.0).contains(&v))
    } else {
        alpha
            .parse::<f64>()
            .ok()
            .is_some_and(|v| (0.0..=1.0).contains(&v))
    }
}

fn parse_rgb_channel(token: &str) -> Option<u8> {
    if let Some(pct) = token.strip_suffix('%') {
        let v: f64 = pct.trim().parse().ok()?;
        if !(0.0..=100.0).contains(&v) {
            return None;
        }
        Some(((v / 100.0) * 255.0).round() as u8)
    } else {
        let v: f64 = token.parse().ok()?;
        if !(0.0..=255.0).contains(&v) {
            return None;
        }
        Some(v.round() as u8)
    }
}

fn parse_rgb_fn(inner: &str) -> Option<String> {
    let (channels, alpha) = split_color_args(inner)?;
    if let Some(a) = alpha
        && !validate_alpha(a)
    {
        return None;
    }
    let r = parse_rgb_channel(channels[0])?;
    let g = parse_rgb_channel(channels[1])?;
    let b = parse_rgb_channel(channels[2])?;
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

fn parse_hsl_fn(inner: &str) -> Option<String> {
    let (channels, alpha) = split_color_args(inner)?;
    if let Some(a) = alpha
        && !validate_alpha(a)
    {
        return None;
    }
    let h_raw = channels[0]
        .strip_suffix("deg")
        .unwrap_or(channels[0])
        .trim();
    let h: f64 = h_raw.parse().ok()?;
    if !h.is_finite() {
        return None;
    }
    let s_pct: f64 = channels[1].strip_suffix('%')?.trim().parse().ok()?;
    let l_pct: f64 = channels[2].strip_suffix('%')?.trim().parse().ok()?;
    if !s_pct.is_finite()
        || !l_pct.is_finite()
        || !(0.0..=100.0).contains(&s_pct)
        || !(0.0..=100.0).contains(&l_pct)
    {
        return None;
    }
    let h = h.rem_euclid(360.0);
    let s = s_pct / 100.0;
    let l = l_pct / 100.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r1, g1, b1) = match h as u32 {
        0..60 => (c, x, 0.0),
        60..120 => (x, c, 0.0),
        120..180 => (0.0, c, x),
        180..240 => (0.0, x, c),
        240..300 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let r = ((r1 + m) * 255.0).round() as u8;
    let g = ((g1 + m) * 255.0).round() as u8;
    let b = ((b1 + m) * 255.0).round() as u8;
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_rgb_and_hsl_colors() {
        assert_eq!(parse_color_hex("#abc"), Some("#AABBCC".to_owned()));
        assert_eq!(parse_color_hex("#112233ff"), Some("#112233".to_owned()));
        assert_eq!(
            parse_color_hex("rgb(255, 0, 128)"),
            Some("#FF0080".to_owned())
        );
        assert_eq!(
            parse_color_hex("rgb(100% 50% 0% / 50%)"),
            Some("#FF8000".to_owned())
        );
        assert_eq!(
            parse_color_hex("hsl(120deg, 100%, 50%)"),
            Some("#00FF00".to_owned())
        );
        assert_eq!(parse_color_hex("#112233\nextra"), None);
    }
}
