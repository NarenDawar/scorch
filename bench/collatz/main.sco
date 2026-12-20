export fn main() {
    let n = score("#n", "bench");
    score("#out", "bench") = collatz_steps(n);
}

fn collatz_steps(n: int) -> int {
    var x = n;
    var steps = 0;
    while x != 1 {
        if x % 2 == 0 {
            x = x / 2;
        } else {
            x = 3 * x + 1;
        }
        steps += 1;
    }
    return steps;
}
