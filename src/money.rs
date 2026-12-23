use serde::{Deserialize, Serialize};
use std::fmt;

/// Exact decimal representation backed by signed integer minor units.
/// Avoids binary floating-point rounding completely.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Decimal {
    /// Scaled integer value (`value * 10^-scale`).
    units: i128,
    scale: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundingMode {
    HalfUp,
    HalfEven,
    Truncate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignFormat {
    /// Leading minus for negative values, no sign for positive.
    LeadingMinus,
    /// Trailing minus for negative values, no sign for positive.
    TrailingMinus,
    /// Always positive magnitude (direction is carried by the D/C Sens column).
    Unsigned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaddingFormat {
    LeftSpace,
    LeftZero,
    RightSpace,
}

impl Decimal {
    pub const ZERO: Self = Self { units: 0, scale: 3 };

    pub fn from_units(units: i128, scale: u8) -> Self {
        Self { units, scale }
    }

    pub fn is_zero(self) -> bool {
        self.units == 0
    }

    pub fn is_negative(self) -> bool {
        self.units < 0
    }

    pub fn abs(self) -> Self {
        Self {
            units: self.units.abs(),
            scale: self.scale,
        }
    }

    /// Parses a decimal string such as `"123.450"`, `"123,450"`, `"1 234,50"`, or `"-1.000"`.
    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("empty amount".into());
        }

        let compact: String = trimmed
            .chars()
            .filter(|c| !matches!(c, ' ' | '\u{00A0}' | '\u{202F}' | '_'))
            .collect();

        let (negative, rest) = if let Some(s) = compact.strip_prefix('-') {
            (true, s)
        } else if let Some(s) = compact.strip_prefix('+') {
            (false, s)
        } else {
            (false, compact.as_str())
        };

        if rest.is_empty() {
            return Err(format!("invalid decimal amount: '{input}'"));
        }

        // Normalize decimal separator: if both '.' and ',' exist, the last one is decimal.
        let last_dot = rest.rfind('.');
        let last_comma = rest.rfind(',');
        let sep_pos = match (last_dot, last_comma) {
            (Some(d), Some(c)) => Some(d.max(c)),
            (Some(d), None) => Some(d),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        };

        let (int_part, frac_part) = match sep_pos {
            Some(pos) => {
                let (i, f_with_sep) = rest.split_at(pos);
                let f = &f_with_sep[1..];
                let i_clean: String = i.chars().filter(|c| *c != '.' && *c != ',').collect();
                (i_clean, f.to_string())
            }
            None => (rest.to_string(), String::new()),
        };

        if int_part.is_empty() && frac_part.is_empty() {
            return Err(format!("invalid decimal amount: '{input}'"));
        }
        if !int_part.chars().all(|c| c.is_ascii_digit())
            || !frac_part.chars().all(|c| c.is_ascii_digit())
        {
            return Err(format!("invalid decimal amount: '{input}'"));
        }
        if frac_part.len() > 18 {
            return Err(format!("decimal precision too large: '{input}'"));
        }

        let mut digits = String::with_capacity(int_part.len() + frac_part.len());
        digits.push_str(if int_part.is_empty() { "0" } else { &int_part });
        digits.push_str(&frac_part);

        let magnitude: i128 = digits
            .parse()
            .map_err(|_| format!("amount out of range: '{input}'"))?;
        let units = if negative { -magnitude } else { magnitude };

        Ok(Self {
            units,
            scale: frac_part.len() as u8,
        })
    }

    pub fn rescale(self, target_scale: u8, mode: RoundingMode) -> Self {
        if self.scale == target_scale {
            return self;
        }
        if target_scale > self.scale {
            let factor = 10_i128.pow((target_scale - self.scale) as u32);
            return Self {
                units: self.units * factor,
                scale: target_scale,
            };
        }

        let diff = (self.scale - target_scale) as u32;
        let factor = 10_i128.pow(diff);
        let negative = self.units < 0;
        let abs_units = self.units.abs();
        let quotient = abs_units / factor;
        let remainder = abs_units % factor;

        let rounded = match mode {
            RoundingMode::Truncate => quotient,
            RoundingMode::HalfUp => {
                if remainder * 2 >= factor {
                    quotient + 1
                } else {
                    quotient
                }
            }
            RoundingMode::HalfEven => {
                let twice = remainder * 2;
                if twice > factor || (twice == factor && quotient % 2 == 1) {
                    quotient + 1
                } else {
                    quotient
                }
            }
        };

        Self {
            units: if negative { -rounded } else { rounded },
            scale: target_scale,
        }
    }

    fn align(self, other: Self) -> (i128, i128, u8) {
        let scale = self.scale.max(other.scale);
        (
            self.rescale(scale, RoundingMode::Truncate).units,
            other.rescale(scale, RoundingMode::Truncate).units,
            scale,
        )
    }

    pub fn checked_add(self, other: Self) -> Result<Self, String> {
        let (a, b, scale) = self.align(other);
        a.checked_add(b)
            .map(|units| Self { units, scale })
            .ok_or_else(|| "decimal addition overflow".into())
    }

    pub fn checked_sub(self, other: Self) -> Result<Self, String> {
        let (a, b, scale) = self.align(other);
        a.checked_sub(b)
            .map(|units| Self { units, scale })
            .ok_or_else(|| "decimal subtraction overflow".into())
    }

    pub fn eq_value(self, other: Self) -> bool {
        let scale = self.scale.max(other.scale);
        self.rescale(scale, RoundingMode::Truncate).units
            == other.rescale(scale, RoundingMode::Truncate).units
    }

    pub fn to_canonical_string(self, fraction_digits: u8, mode: RoundingMode) -> String {
        self.format_raw(fraction_digits, '.', mode, SignFormat::LeadingMinus)
    }

    pub fn format_raw(
        self,
        fraction_digits: u8,
        decimal_separator: char,
        mode: RoundingMode,
        sign_format: SignFormat,
    ) -> String {
        let scaled = self.rescale(fraction_digits, mode);
        let negative = scaled.units < 0;
        let abs = scaled.units.abs();

        let number = if fraction_digits == 0 {
            abs.to_string()
        } else {
            let divisor = 10_i128.pow(fraction_digits as u32);
            let int_part = abs / divisor;
            let frac_part = abs % divisor;
            format!(
                "{int_part}{decimal_separator}{frac_part:0width$}",
                width = fraction_digits as usize
            )
        };

        match (sign_format, negative) {
            (SignFormat::LeadingMinus, true) => format!("-{number}"),
            (SignFormat::TrailingMinus, true) => format!("{number}-"),
            _ => number,
        }
    }

    pub fn format_fixed_width(
        self,
        width: usize,
        fraction_digits: u8,
        decimal_separator: char,
        rounding: RoundingMode,
        sign_format: SignFormat,
        padding: PaddingFormat,
    ) -> Result<String, String> {
        let raw = self.format_raw(fraction_digits, decimal_separator, rounding, sign_format);
        if raw.len() > width {
            return Err(format!(
                "formatted amount '{raw}' exceeds fixed width {width}"
            ));
        }

        let pad_len = width - raw.len();
        let padded = match padding {
            PaddingFormat::LeftSpace => format!("{}{raw}", " ".repeat(pad_len)),
            PaddingFormat::RightSpace => format!("{raw}{}", " ".repeat(pad_len)),
            PaddingFormat::LeftZero => {
                if let Some(rest) = raw.strip_prefix('-') {
                    format!("-{}{rest}", "0".repeat(pad_len))
                } else {
                    format!("{}{raw}", "0".repeat(pad_len))
                }
            }
        };
        Ok(padded)
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_raw(self.scale, '.', RoundingMode::Truncate, SignFormat::LeadingMinus))
    }
}
