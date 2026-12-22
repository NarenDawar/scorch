// call: main
// expect: #p0 res = -5
// expect: #p1 res = -4
// expect: #p2 res = -1

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    for i in 0..3 {
        let v = i * i - 5;
        run "scoreboard players set #p{i} res {v}";
    }
}
