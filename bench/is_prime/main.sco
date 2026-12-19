export fn main() {
    let n = score("#n", "bench");
    score("#out", "bench") = is_prime(n);
}

fn is_prime(n: int) -> int {
    if n < 2 {
        return 0;
    }
    var d = 2;
    while d * d <= n {
        if n % d == 0 {
            return 0;
        }
        d += 1;
    }
    return 1;
}
