export fn main() {
    let a = score("#a", "bench");
    let b = score("#b", "bench");
    score("#out", "bench") = gcd(a, b);
}

fn gcd(a: int, b: int) -> int {
    var x = a;
    var y = b;
    while y != 0 {
        let t = x % y;
        x = y;
        y = t;
    }
    return x;
}
