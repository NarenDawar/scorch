// call: main
// expect: #sum res = 15
// expect: #first res = 5
// expect: #last res = 0

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

var a: [int; 6];

export fn main() {
    for i in 0..6 {
        a[i] = i;
    }
    var sum = 0;
    for i in 0..6 {
        sum += a[i];
    }
    score("#sum", "res") = sum;
    for i in 0..3 {
        let j = 5 - i;
        let t = a[i];
        a[i] = a[j];
        a[j] = t;
    }
    score("#first", "res") = a[0];
    score("#last", "res") = a[5];
}
