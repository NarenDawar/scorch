// call: main
// expect: #out res = -2147483648
// expect: #c res = -2147483648

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    run "scoreboard players set #in res -2147483648";
    let v = score("#in", "res");
    run "scoreboard players set #out res {v}";
    let m = -2147483647 - 1;
    run "scoreboard players set #c res {m}";
}
