// call: main
// expect: #three res = 21
// expect: #four res = 12

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#three", "res") = f(1, 2, 3);
    score("#four", "res") = f(1, 2, 4);
}

fn f(a: int, b: int, n: int) -> int {
    if n == 0 {
        return a * 10 + b;
    }
    return f(b, a, n - 1);
}
