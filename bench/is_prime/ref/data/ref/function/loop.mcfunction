scoreboard players operation $t ref = $n ref
scoreboard players operation $t ref %= $d ref
execute if score $t ref matches 0 run return run scoreboard players set #out bench 0
scoreboard players add $d ref 1
scoreboard players operation $sq ref = $d ref
scoreboard players operation $sq ref *= $d ref
execute if score $sq ref <= $n ref run function ref:loop
