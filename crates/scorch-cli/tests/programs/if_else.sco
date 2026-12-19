// call: main
// expect: #neg res = 3
// expect: #zero res = 2
// expect: #small res = 1
// expect: #big res = 4

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#neg", "res") = classify(-3);
    score("#zero", "res") = classify(0);
    score("#small", "res") = classify(5);
    score("#big", "res") = classify(100);
}

fn classify(n: int) -> int {
    if n < 0 {
        return 3;
    } else if n == 0 {
        return 2;
    } else if n < 10 {
        return 1;
    } else {
        return 4;
    }
}
