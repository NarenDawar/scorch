scoreboard players operation $p ref = $e ref
scoreboard players operation $p ref %= $two ref
execute if score $p ref matches 1 run scoreboard players operation $r ref *= $b ref
execute if score $p ref matches 1 run scoreboard players operation $r ref %= $m ref
scoreboard players operation $b ref *= $b ref
scoreboard players operation $b ref %= $m ref
scoreboard players operation $e ref /= $two ref
execute if score $e ref matches 1.. run function ref:loop
