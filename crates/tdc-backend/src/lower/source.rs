//! What is looked at in a text of code: only whether it is one expression. Nothing here compiles or runs code.

/// Whether a text can stand in a parameter as one Python expression: one line, with every bracket and quote closed.
pub fn one_expression(s: &str) -> bool {
    !s.trim().is_empty() && !s.contains(['\n', '\r']) && !s.trim_start().starts_with('=') && balanced(s)
}

fn balanced(s: &str) -> bool {
    let (mut stack, mut quote, mut skip) = (vec![], None, false);
    for c in s.chars() {
        if skip {
            skip = false;
        } else if let Some(q) = quote {
            match c {
                '\\' => skip = true,
                c if c == q => quote = None,
                _ => {}
            }
        } else {
            match c {
                '\'' | '"' => quote = Some(c),
                '#' | ';' => return false,
                '(' | '[' | '{' => stack.push(c),
                ')' | ']' | '}' => {
                    let open = [('(', ')'), ('[', ']'), ('{', '}')].iter().find(|p| p.1 == c).expect("listed").0;
                    if stack.pop() != Some(open) {
                        return false;
                    }
                }
                _ => {}
            }
        }
    }
    stack.is_empty() && quote.is_none()
}
