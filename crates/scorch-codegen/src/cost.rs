pub fn cost_of_line(line: &str) -> u32 {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return 0;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens[0] == "return" && tokens.get(1) == Some(&"run") {
        return cost_of_line(&tokens[2..].join(" "));
    }
    if tokens[0] == "execute" {
        let run_index = tokens.iter().position(|&t| t == "run");
        match run_index {
            Some(idx) => {
                let k = tokens[1..idx]
                    .iter()
                    .filter(|&&t| t == "if" || t == "unless")
                    .count() as u32;
                let rest = tokens[idx + 1..].join(" ");
                1 + k.saturating_sub(1) + cost_of_line(&rest)
            }
            None => {
                let k = tokens[1..]
                    .iter()
                    .filter(|&&t| t == "if" || t == "unless")
                    .count() as u32;
                1 + k
            }
        }
    } else {
        1
    }
}
