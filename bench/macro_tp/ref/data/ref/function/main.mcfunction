# tricks: storage frame for macro values, one-line macro setter, entry-guarded self-recursive loop tested at end
scoreboard players set $i ref 0
scoreboard players set $v ref -7
execute if score $i ref < #n bench run function ref:loop
scoreboard players operation #out bench = #n bench
