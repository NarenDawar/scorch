export fn main() {
    let n = score("#n", "bench");
    score("#out", "bench") = isqrt(n);
}

fn isqrt(n: int) -> int {
    if n < 2 {
        return n;
    }
    var x = n;
    var y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    return x;
}
