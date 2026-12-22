export fn main() {
    let n = score("#n", "bench");
    for i in 0..n {
        let v = i * 3 - 7;
        run "scoreboard players set #p{i} bench {v}";
    }
    score("#out", "bench") = n;
}
