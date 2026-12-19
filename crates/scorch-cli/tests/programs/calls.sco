// call: main
// expect: #r1 res = 10
// expect: #r2 res = 10
// expect: #r3 res = 14
// expect: #side res = 3

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#side", "res") = 0;
    bump();
    score("#r1", "res") = add(mul(2, 3), 4);
    score("#r2", "res") = add(add(1, 2), add(3, 4));
    score("#r3", "res") = stack(5);
}

fn mul(a: int, b: int) -> int {
    return a * b;
}

fn add(a: int, b: int) -> int {
    return a + b;
}

fn sub(a: int, b: int) -> int {
    return a - b;
}

fn stack(a: int) -> int {
    return add(mul(a, 2), sub(a, 1));
}

fn bump() {
    score("#side", "res") += 3;
}
