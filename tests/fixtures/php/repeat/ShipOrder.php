<?php

namespace App\Http\Actions;

class ShipOrder
{
    public function __invoke(Request $request, int $id)
    {
        try {
            $order = Order::with("lines")->findOrFail($id);
            foreach ($order->lines as $line) {
                $line->product->decrement("stock", $line->quantity);
            }
            $order->update(["shipped_at" => now()]);

            return redirect()->route('orders.index')->with('status', 'Order shipped');
        } catch (RuntimeException $e) {
            report($e);
            session()->flash('error', $e->getMessage());

            return redirect()->back()->withInput();
        }
    }
}
