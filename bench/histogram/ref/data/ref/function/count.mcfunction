$scoreboard players operation $v ref = #d$(i) ref
scoreboard players operation $v ref %= #8 ref
execute store result storage ref:s m.v int 1 run scoreboard players get $v ref
function ref:bump with storage ref:s m
scoreboard players add $i ref 1
execute store result storage ref:s m.i int 1 run scoreboard players get $i ref
execute if score $i ref matches ..63 run function ref:count with storage ref:s m
