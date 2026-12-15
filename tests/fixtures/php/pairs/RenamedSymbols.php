<?php

namespace App\Freight;

class Haulage
{
    public function costOf(Consignment $consignment): float
    {
        $weight = $consignment->mass();
        $zone = $this->regions->find($consignment->target());
        $base = $this->tariffs->startingFee($zone);
        if ($weight > 20) {
            $base = $base + $this->tariffs->overweightFee($weight - 20);
        }
        if ($consignment->needsCare()) {
            $base = $base * 1.25;
        }
        $this->journal->notice('priced shipment');

        return round($base, 2);
    }
}
