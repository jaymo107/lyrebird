<?php

namespace App\Billing;

class Invoice
{
    public function calculateTotals(array $lines, float $taxRate): array
    {
        $subtotal = 0;
        $discount = 0;
        foreach ($lines as $line) {
            $subtotal += $line['price'] * $line['quantity'];
            if ($line['quantity'] >= 10) {
                $discount += $line['price'] * $line['quantity'] * 0.05;
            }
        }
        $taxable = $subtotal - $discount;
        $tax = round($taxable * $taxRate, 2);
        $this->subtotal = $subtotal;
        $this->discount = $discount;
        $this->tax = $tax;

        return ['subtotal' => $subtotal, 'discount' => $discount, 'tax' => $tax, 'total' => $taxable + $tax];
    }
}
