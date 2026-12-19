// call: main
// expect: #add_min res = 0
// expect: #sub_min res = 0
// expect: #lt_min res = 0
// expect: #gt_max res = 0
// expect: #le_max res = 1
// expect: #mul_neg_one res = -2147483648
// expect: #add_max res = -1
// expect: #sub_max res = 1
// expect: #div_zero res = -2147483648
// expect: #rem_zero res = -2147483648

#[load]
fn init() {
    run "scoreboard objectives add res dummy";
}

export fn main() {
    score("#x", "res") = -2147483648;
    let x = score("#x", "res");
    score("#add_min", "res") = x + (-2147483648);
    score("#sub_min", "res") = x - (-2147483648);
    score("#lt_min", "res") = 0;
    if x < (-2147483648) {
        score("#lt_min", "res") = 1;
    }
    score("#gt_max", "res") = 0;
    if x > 2147483647 {
        score("#gt_max", "res") = 1;
    }
    score("#le_max", "res") = 0;
    if x <= 2147483647 {
        score("#le_max", "res") = 1;
    }
    score("#mul_neg_one", "res") = x * (-1);
    score("#add_max", "res") = x + 2147483647;
    score("#sub_max", "res") = x - 2147483647;
    score("#div_zero", "res") = x / 0;
    score("#rem_zero", "res") = x % 0;
}
