execute if score $n ref matches ..1 run return run scoreboard players operation $r ref = $n ref
data modify storage ref:s s append value {}
execute store result storage ref:s s[-1].n int 1 run scoreboard players get $n ref
scoreboard players remove $n ref 1
function ref:fib
execute store result storage ref:s s[-1].a int 1 run scoreboard players get $r ref
execute store result score $n ref run data get storage ref:s s[-1].n
scoreboard players remove $n ref 2
function ref:fib
execute store result score $t ref run data get storage ref:s s[-1].a
scoreboard players operation $r ref += $t ref
data remove storage ref:s s[-1]
