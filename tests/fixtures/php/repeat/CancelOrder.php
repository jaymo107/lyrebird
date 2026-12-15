<?php

namespace App\Http\Actions;

class CancelOrder
{
    public function __invoke(Request $request, int $id)
    {
        try {
            $order = Order::findOrFail($id);
            $order->cancel();
            $this->refunds->issue($order);

            return redirect()->route('orders.index')->with('status', 'Order cancelled');
        } catch (RuntimeException $e) {
            report($e);
            session()->flash('error', $e->getMessage());

            return redirect()->back()->withInput();
        }
    }
}
