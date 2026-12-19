export fn main() {
    let n = score("#n", "bench");
    score("#out", "bench") = fib(n);
}

fn fib(n: int) -> int {
    var a = 0;
    var b = 1;
    var i = 0;
    while i < n {
        let t = a + b;
        a = b;
        b = t;
        i += 1;
    }
    return a;
}
