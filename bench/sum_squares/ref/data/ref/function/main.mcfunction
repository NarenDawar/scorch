# tricks: direct score conditions, add immediate, entry-guarded self-recursive loop tested at end
scoreboard players set $t ref 0
scoreboard players set $i ref 0
execute if score $i ref < #n bench run function ref:loop
scoreboard players operation #out bench = $t ref
