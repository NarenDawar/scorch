execute store result storage ref:s m.p int 1 run scoreboard players get $i ref
scoreboard players operation $q ref = $i ref
scoreboard players remove $q ref 1
execute store result storage ref:s m.q int 1 run scoreboard players get $q ref
function ref:take with storage ref:s m
scoreboard players add $i ref 1
execute if score $i ref matches ..15 run function ref:outer
