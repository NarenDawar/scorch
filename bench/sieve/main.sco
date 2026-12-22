const N: int = 100;
var composite: [bool; N];

export fn main() {
    var count = 0;
    for i in 2..N {
        if !composite[i] {
            count += 1;
            var j = i * i;
            while j < N {
                composite[j] = true;
                j += i;
            }
        }
    }
    score("#out", "bench") = count;
}
