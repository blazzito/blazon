//! Calculadora: `12 * (3 + 4)`, `200 + 15%`, `15% de 200`, `raiz(2)^3`.

use std::f64::consts;

/// Lo pegado por error no merece más trabajo, ni más pila.
const MAX_LENGTH: usize = 200;

/// Resultado de una operación. Un número suelto no lo es: buscar `7` debe
/// encontrar 7-Zip.
pub fn evaluate(text: &str) -> Option<f64> {
    if text.len() > MAX_LENGTH {
        return None;
    }
    let mut parser = Parser {
        rest: text,
        operated: false,
    };
    let value = parser.sum()?;
    parser.skip_spaces();
    (parser.rest.is_empty() && parser.operated && value.is_finite()).then_some(value)
}

/// Hasta 12 cifras, sin ceros sobrantes ni errores como `0,30000000000000004`.
pub fn format(value: f64, decimal: char) -> String {
    let rounded: f64 = format!("{value:.11e}").parse().unwrap_or(value);
    let size = rounded.abs();
    let text = if size >= 1e15 || (size > 0.0 && size < 1e-9) {
        format!("{rounded:e}")
    } else if rounded == 0.0 {
        // Evita el cero negativo.
        "0".into()
    } else {
        rounded.to_string()
    };
    text.replace('.', &decimal.to_string())
}

struct Parser<'a> {
    rest: &'a str,
    /// Si ha aparecido algo que calcular.
    operated: bool,
}

/// Un porcentaje suelto, que al sumar o restar es relativo a lo anterior.
struct Term {
    value: f64,
    percent: bool,
}

impl Parser<'_> {
    fn sum(&mut self) -> Option<f64> {
        let mut total = self.product()?.value;
        while let Some(sign) = self.take(&['+', '-', '−']) {
            self.operated = true;
            let term = self.product()?;
            let value = if term.percent {
                total * term.value
            } else {
                term.value
            };
            total += if sign == '+' { value } else { -value };
        }
        Some(total)
    }

    fn product(&mut self) -> Option<Term> {
        let mut total = self.signed()?;
        loop {
            let divides = match self.take(&['*', '×', '·', '/', '÷']) {
                Some(symbol) => matches!(symbol, '/' | '÷'),
                None if self.take_word(&["x", "de", "of"]).is_some() => false,
                // `2(3 + 4)` y `2pi`.
                None if self.next_is(|c| c == '(' || c.is_alphabetic()) => false,
                None => return Some(total),
            };
            self.operated = true;
            let by = self.signed()?.value;
            total = Term {
                value: if divides {
                    total.value / by
                } else {
                    total.value * by
                },
                percent: false,
            };
        }
    }

    fn signed(&mut self) -> Option<Term> {
        if self.take(&['-', '−']).is_some() {
            let term = self.signed()?;
            return Some(Term {
                value: -term.value,
                ..term
            });
        }
        let base = self.atom()?;
        if self.take(&['^']).is_some() {
            self.operated = true;
            return Some(Term {
                value: base.powf(self.signed()?.value),
                percent: false,
            });
        }
        let percent = self.take(&['%']).is_some();
        self.operated |= percent;
        Some(Term {
            value: if percent { base / 100.0 } else { base },
            percent,
        })
    }

    fn atom(&mut self) -> Option<f64> {
        if self.take(&['(']).is_some() {
            let value = self.sum()?;
            // El paréntesis final se puede omitir mientras se escribe.
            if self.take(&[')']).is_none() && !self.rest.is_empty() {
                return None;
            }
            return Some(value);
        }
        if self.next_is(char::is_alphabetic) {
            return self.name();
        }
        let end = self
            .rest
            .find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
            .unwrap_or(self.rest.len());
        let (number, rest) = self.rest.split_at(end);
        self.rest = rest;
        number.replace(',', ".").parse().ok()
    }

    fn name(&mut self) -> Option<f64> {
        let end = self
            .rest
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        let function: fn(f64) -> f64 = match name.to_lowercase().as_str() {
            "pi" | "π" => {
                self.operated = true;
                return Some(consts::PI);
            }
            "e" => return Some(consts::E),
            "sqrt" | "raiz" | "raíz" => f64::sqrt,
            "sin" | "sen" => f64::sin,
            "cos" => f64::cos,
            "tan" => f64::tan,
            "ln" => f64::ln,
            "log" => f64::log10,
            "abs" => f64::abs,
            _ => return None,
        };
        self.operated = true;
        // Exige paréntesis: `cos` también es el principio de muchos nombres.
        self.next_is(|c| c == '(')
            .then(|| self.atom().map(function))?
    }

    fn take(&mut self, symbols: &[char]) -> Option<char> {
        self.skip_spaces();
        let symbol = self.rest.chars().next().filter(|c| symbols.contains(c))?;
        self.rest = &self.rest[symbol.len_utf8()..];
        Some(symbol)
    }

    /// Una palabra entera, y con algo detrás.
    fn take_word(&mut self, words: &[&str]) -> Option<()> {
        self.skip_spaces();
        let rest = words.iter().find_map(|word| {
            self.rest
                .strip_prefix(word)
                .filter(|rest| rest.starts_with(|c: char| !c.is_alphabetic()))
        })?;
        self.rest = rest;
        Some(())
    }

    fn next_is(&mut self, accepts: impl Fn(char) -> bool) -> bool {
        self.skip_spaces();
        self.rest.starts_with(accepts)
    }

    fn skip_spaces(&mut self) {
        self.rest = self.rest.trim_start();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(text: &str) -> Option<String> {
        evaluate(text).map(|value| format(value, ','))
    }

    #[test]
    fn follows_the_usual_order() {
        for (text, expected) in [
            ("2+3*4", "14"),
            ("(2 + 3) * 4", "20"),
            ("10-4-3", "3"),
            ("2^3^2", "512"),
            ("-2^2", "-4"),
            ("7/2", "3,5"),
            ("2 * -3", "-6"),
            ("2(3+4)", "14"),
            ("3x4", "12"),
            ("(1+2", "3"),
        ] {
            assert_eq!(result(text).as_deref(), Some(expected), "{text}");
        }
    }

    #[test]
    fn accepts_both_decimal_marks_and_rounds() {
        assert_eq!(result("0,1 + 0.2").as_deref(), Some("0,3"));
        assert_eq!(result("1/3").as_deref(), Some("0,333333333333"));
        assert_eq!(result("10^20").as_deref(), Some("1e20"));
        assert_eq!(result("1-1").as_deref(), Some("0"));
    }

    #[test]
    fn understands_percentages() {
        assert_eq!(result("200 + 15%").as_deref(), Some("230"));
        assert_eq!(result("200 - 10%").as_deref(), Some("180"));
        assert_eq!(result("15% de 200").as_deref(), Some("30"));
        assert_eq!(result("200 * 15%").as_deref(), Some("30"));
    }

    #[test]
    fn knows_functions_and_constants() {
        assert_eq!(result("raiz(16)+1").as_deref(), Some("5"));
        assert_eq!(result("2pi").as_deref(), Some("6,28318530718"));
        assert_eq!(result("log(1000)").as_deref(), Some("3"));
    }

    #[test]
    fn ordinary_searches_are_not_operations() {
        for text in [
            "",
            "7",
            "7-zip",
            "e",
            "notepad++",
            "code",
            "1/0",
            "2+",
            "c",
            "cos",
            "1.2.3+1",
            "x 2",
        ] {
            assert_eq!(result(text), None, "{text}");
        }
        assert_eq!(evaluate(&"(".repeat(100_000)), None);
    }
}
