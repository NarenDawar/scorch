export fn main() {
    let n = score("#n", "bench");
    score("#out", "bench") = sum_squares(n);
}

fn sum_squares(n: int) -> int {
    var total = 0;
    for i in 0..n {
        total += i * i;
    }
    return total;
}
