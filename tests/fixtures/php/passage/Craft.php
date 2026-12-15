<?php

namespace App\Actions\Forge;

class CraftFromBlueprint
{
    public function execute(int $playerId, Blueprint $blueprint): Equipment
    {
        $player = $this->players->find($playerId);
        if (! $player->isAlive()) {
            throw new RuntimeException('Player is dead');
        }
        if ($player->energy < $this->energyCost) {
            throw new RuntimeException('Not enough energy');
        }
        $inventory = $player->inventory()->lockForUpdate()->first();
        if ($inventory->freeSlots() < 1) {
            throw new RuntimeException('Inventory is full');
        }
        $player->energy -= $this->energyCost;
        $forge = $player->buildings()->where('type', 'forge')->firstOrFail();
        $quality = $this->dice->roll(1, 20) + $forge->level;
        $tier = match (true) {
            $quality >= 25 => 'masterwork',
            $quality >= 15 => 'fine',
            default => 'common',
        };
        $this->materials->consume($inventory, $blueprint->materials);
        $item = Equipment::forge($blueprint, $tier);
        event(new ItemForged($player, $item));

        return $item;
    }
}
