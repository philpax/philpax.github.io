pub use paxsite_content::slugify;

pub fn pluralize(s: &str, count: usize) -> String {
    if count == 1 {
        s.to_string()
    } else {
        format!("{s}s")
    }
}

// massively inefficient but who cares
pub fn number_to_comma_separated_string(number: usize) -> String {
    if number == 0 {
        return "0".to_string();
    }
    let mut temp = vec![];
    let mut number = number;
    while number > 0 {
        temp.push(number % 1000);
        number /= 1000;
    }
    temp.reverse();
    let mut output = String::new();
    for (i, n) in temp.iter().enumerate() {
        if i > 0 {
            output.push(',');
            output.push_str(&format!("{n:03}"));
        } else {
            output.push_str(&n.to_string());
        }
    }
    output
}
