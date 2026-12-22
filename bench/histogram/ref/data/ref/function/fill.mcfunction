scoreboard players operation $x ref *= #13 ref
scoreboard players add $x ref 7
scoreboard players operation $x ref %= #101 ref
$scoreboard players operation #d$(i) ref = $x ref
scoreboard players add $i ref 1
execute store result storage ref:s m.i int 1 run scoreboard players get $i ref
execute if score $i ref matches ..63 run function ref:fill with storage ref:s m
