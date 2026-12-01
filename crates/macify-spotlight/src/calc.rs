//! The calculator row of Spotlight: "12*(3+4)", "sqrt(16)+2^3", "15% * 80". Numbers take a comma or a point; `^`
//! binds to the right; `%` after a value means hundredths unless another value follows (then it is the remainder).

/// Longer texts are not read as arithmetic, and nesting stops here: a pasted document must not exhaust the stack.
const LIMIT: usize = 200;
const DEPTH: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token<'a> {
    Number(f64),
    Word(&'a str),
    Op(char),
}

fn tokenize(text: &str) -> Option<Vec<Token<'_>>> {
    let mut tokens = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let taken = if first.is_ascii_digit() || ((first == '.' || first == ',') && rest[1..].starts_with(|c: char| c.is_ascii_digit())) {
            let digits = |from: &str| from.find(|c: char| !c.is_ascii_digit()).unwrap_or(from.len());
            let mut end = digits(rest);
            if rest[end..].starts_with(['.', ',']) && rest[end + 1..].starts_with(|c: char| c.is_ascii_digit()) {
                end += 1 + digits(&rest[end + 1..]);
            }
            tokens.push(Token::Number(rest[..end].replace(',', ".").parse().ok()?));
            end
        } else if first.is_ascii_lowercase() {
            let end = rest.find(|c: char| !c.is_ascii_lowercase()).unwrap_or(rest.len());
            tokens.push(Token::Word(&rest[..end]));
            end
        } else {
            let op = match first {
                '×' => '*',
                '÷' => '/',
                '+' | '-' | '*' | '/' | '^' | '%' | '(' | ')' => first,
                _ => return None,
            };
            tokens.push(Token::Op(op));
            first.len_utf8()
        };
        rest = rest[taken..].trim_start();
    }
    Some(tokens)
}

fn function(name: &str) -> Option<fn(f64) -> f64> {
    Some(match name {
        "sqrt" => f64::sqrt,
        "abs" => f64::abs,
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "ln" => f64::ln,
        "log" => f64::log10,
        "exp" => f64::exp,
        // as JavaScript rounds: halves go up
        "round" => |v| (v + 0.5).floor(),
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        _ => return None,
    })
}

struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    at: usize,
    depth: u32,
}

impl Parser<'_> {
    fn eat(&mut self, op: char) -> bool {
        let found = self.tokens.get(self.at) == Some(&Token::Op(op));
        self.at += usize::from(found);
        found
    }

    /// A `%` here is followed by a value: it takes a remainder.
    fn remainder(&self) -> bool {
        self.tokens.get(self.at) == Some(&Token::Op('%'))
            && matches!(self.tokens.get(self.at + 1), Some(Token::Number(_) | Token::Word(_) | Token::Op('(')))
    }

    fn expression(&mut self) -> Option<f64> {
        let mut value = self.term()?;
        loop {
            if self.eat('+') {
                value += self.term()?;
            } else if self.eat('-') {
                value -= self.term()?;
            } else {
                return Some(value);
            }
        }
    }

    fn term(&mut self) -> Option<f64> {
        let mut value = self.power()?;
        loop {
            if self.eat('*') {
                value *= self.power()?;
            } else if self.eat('/') {
                value /= self.power()?;
            } else if self.remainder() {
                self.at += 1;
                value %= self.power()?;
            } else {
                return Some(value);
            }
        }
    }

    fn power(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > DEPTH {
            return None;
        }
        let base = self.unary()?;
        let value = if self.eat('^') { base.powf(self.power()?) } else { base };
        self.depth -= 1;
        Some(value)
    }

    fn unary(&mut self) -> Option<f64> {
        let mut negative = false;
        loop {
            if self.eat('-') {
                negative = !negative;
            } else if !self.eat('+') {
                break;
            }
        }
        let value = self.postfix()?;
        Some(if negative { -value } else { value })
    }

    fn postfix(&mut self) -> Option<f64> {
        let mut value = self.atom()?;
        while self.tokens.get(self.at) == Some(&Token::Op('%')) && !self.remainder() {
            self.at += 1;
            value /= 100.0;
        }
        Some(value)
    }

    fn atom(&mut self) -> Option<f64> {
        let token = *self.tokens.get(self.at)?;
        self.at += 1;
        match token {
            Token::Number(value) => Some(value),
            Token::Op('(') => {
                let value = self.expression()?;
                self.eat(')').then_some(value)
            }
            Token::Word("pi") => Some(std::f64::consts::PI),
            Token::Word("e") => Some(std::f64::consts::E),
            Token::Word(name) => {
                let apply = function(name)?;
                if !self.eat('(') {
                    return None;
                }
                let value = self.expression()?;
                self.eat(')').then(|| apply(value))
            }
            Token::Op(_) => None,
        }
    }
}

/// The value of an arithmetic expression; `None` for anything else (a bare number is not a calculation).
pub fn evaluate(text: &str) -> Option<f64> {
    if text.len() > LIMIT {
        return None;
    }
    let text = text.trim().to_lowercase();
    let tokens = tokenize(&text)?;
    let computes = tokens.iter().any(|token| match token {
        Token::Op(op) => !matches!(op, '(' | ')'),
        Token::Word(name) => function(name).is_some(),
        Token::Number(_) => false,
    });
    if !computes {
        return None;
    }
    let mut parser = Parser { tokens, at: 0, depth: 0 };
    let value = parser.expression()?;
    (parser.at == parser.tokens.len() && value.is_finite()).then_some(value)
}

/// With twelve significant digits, so 0.1 + 0.2 shows as 0.3.
pub fn show(value: f64) -> String {
    let rounded: f64 = format!("{value:.11e}").parse().unwrap_or(value);
    if rounded == 0.0 {
        return "0".into();
    }
    if (1e-6..1e21).contains(&rounded.abs()) {
        format!("{rounded}")
    } else {
        let text = format!("{rounded:e}");
        match text.split_once('e') {
            Some((digits, exponent)) if !exponent.starts_with('-') => format!("{digits}e+{exponent}"),
            _ => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_with_precedence_powers_and_parentheses() {
        for (text, value) in [("1+2*3", 7.0), ("(1+2)*3", 9.0), ("2^3^2", 512.0), ("-4+10", 6.0), ("10/4", 2.5), ("2 × 3 ÷ 4", 1.5), ("1,5+1", 2.5), (".5+.5", 1.0), ("--2+1", 3.0)] {
            assert_eq!(evaluate(text), Some(value), "{text}");
        }
    }

    #[test]
    fn functions_constants_and_percent() {
        assert_eq!(evaluate("sqrt(16)+2"), Some(6.0));
        assert!((evaluate("2*PI").unwrap() - std::f64::consts::TAU).abs() < 1e-8);
        assert_eq!(evaluate("50%*8"), Some(4.0));
        assert_eq!(evaluate("10 % 3"), Some(1.0));
        assert_eq!(evaluate("abs(-3)"), Some(3.0));
        assert_eq!(evaluate("round(-2.5)"), Some(-2.0));
        assert_eq!(evaluate("log(1000)"), Some(3.0));
    }

    #[test]
    fn anything_that_is_not_a_calculation_gives_nothing() {
        for text in ["5", "notepad", "", "1+", "(1+2", "1/0", "2 +* 3", "chrome 2+2", "pi", "(5)", "sqrt 4", "1..2+1", "привет+1"] {
            assert_eq!(evaluate(text), None, "{text}");
        }
        assert_eq!(evaluate(&"(".repeat(199)), None, "deep nesting is refused, not crashed into");
        assert_eq!(evaluate(&format!("{}1+1", "-".repeat(150))), Some(2.0));
        assert_eq!(evaluate(&"1+".repeat(200)), None);
    }

    #[test]
    fn results_show_without_float_noise() {
        assert_eq!(show(0.1 + 0.2), "0.3");
        assert_eq!(show(1.0 / 3.0), "0.333333333333");
        assert_eq!(show(42.0), "42");
        assert_eq!(show(-0.0), "0");
        assert_eq!(show(1e22), "1e+22");
        assert_eq!(show(2.5e-9), "2.5e-9");
        assert_eq!(show(123456789012345.0), "123456789012000");
    }
}
