# tricks: one storage frame per call, reused for the saved n and the partial sum; matches range for the base case
scoreboard players operation $n ref = #n bench
function ref:fib
scoreboard players operation #out bench = $r ref
