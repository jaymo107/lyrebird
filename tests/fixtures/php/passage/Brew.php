<?php

namespace App\Actions\Alchemy;

class BrewPotion
{
    public function execute(int $playerId, Recipe $recipe): Potion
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
        $strength = 0;
        foreach ($recipe->ingredients as $ingredient) {
            $owned = $inventory->count($ingredient->item_id);
            if ($owned < $ingredient->amount) {
                throw new RuntimeException('Missing '.$ingredient->name);
            }
            $inventory->take($ingredient->item_id, $ingredient->amount);
            $strength += $ingredient->potency * $ingredient->amount;
        }
        $potion = Potion::create(['recipe_id' => $recipe->id, 'strength' => min(100, $strength)]);
        $player->experience->add('alchemy', 12);
        $inventory->put($potion);

        return $potion;
    }
}
