scoreboard players add $count ref 1
scoreboard players operation $j ref = $i ref
scoreboard players operation $j ref *= $i ref
execute if score $j ref matches ..99 run function ref:mark_start
