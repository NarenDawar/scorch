const N: int = 64;
var data: [int; N];
var bins: [int; 8];

export fn main() {
    var x = score("#n", "bench");
    for i in 0..N {
        x = (x * 13 + 7) % 101;
        data[i] = x;
    }
    for i in 0..N {
        bins[data[i] % 8] += 1;
    }
    var hash = 0;
    for b in 0..8 {
        hash = hash * 5 + bins[b];
    }
    score("#out", "bench") = hash;
}
