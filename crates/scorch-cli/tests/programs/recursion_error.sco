// error: E0211

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#r", "res") = fact(5);
}

fn fact(n: int) -> int {
    if n <= 1 {
        return 1;
    }
    return n * fact(n - 1);
}
