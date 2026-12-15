<?php

namespace App\Shipping;

class Parcel
{
    public function priceFor(Shipment $shipment): float
    {
        $weight = $shipment->getWeight();
        $zone = $this->zones->lookup($shipment->getDestination());
        $base = $this->rates->baseRate($zone);
        if ($weight > 20) {
            $base = $base + $this->rates->heavySurcharge($weight - 20);
        }
        if ($shipment->isFragile()) {
            $base = $base * 1.25;
        }
        $this->logger->info('priced shipment');

        return round($base, 2);
    }
}
