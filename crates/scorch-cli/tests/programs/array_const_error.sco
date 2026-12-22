// error: E0223

var a: [int; 2];

export fn main() {
    let x = a[2];
    score("#x", "res") = x;
}
