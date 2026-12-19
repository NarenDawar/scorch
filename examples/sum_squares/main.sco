#[load]
fn init() { run "scoreboard objectives add test dummy"; }

export fn main() { score("#result", "test") = sum_squares(10); }

fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n { total += i * i; }
    return total;
}
