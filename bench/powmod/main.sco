export fn main() {
    let b = score("#b", "bench");
    let e = score("#e", "bench");
    let m = score("#m", "bench");
    score("#out", "bench") = powmod(b, e, m);
}

fn powmod(b: int, e: int, m: int) -> int {
    var r = 1;
    var base = b % m;
    var exp = e;
    while exp > 0 {
        if exp % 2 == 1 {
            r = r * base % m;
        }
        base = base * base % m;
        exp = exp / 2;
    }
    return r;
}
