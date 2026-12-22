export fn main() {
    let n = score("#n", "bench");
    score("#out", "bench") = fib(n);
}

fn fib(n: int) -> int {
    if n < 2 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}
