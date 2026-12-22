const N: int = 16;
var a: [int; N];

export fn main() {
    for i in 0..N {
        a[i] = (i * 7 + 3) % N;
    }
    for i in 1..N {
        let key = a[i];
        var j = i - 1;
        while j >= 0 && a[j] > key {
            a[j + 1] = a[j];
            j -= 1;
        }
        a[j + 1] = key;
    }
    var hash = 0;
    for i in 0..N {
        hash = hash * 3 + a[i];
    }
    score("#out", "bench") = hash;
}
