<?php

namespace App\Http;

class PostController
{
    public function index(Request $request)
    {
        $posts = Post::query()
            ->when($request->filled('tag'), fn ($query) => $query->whereHas('tags', fn ($tags) => $tags->where('slug', $request->tag)))
            ->latest('published_at')
            ->paginate(15);

        return view('posts.index', compact('posts'));
    }

    public function show(Post $post)
    {
        abort_unless($post->isPublished() || auth()->user()?->can('edit', $post), 404);
        $post->increment('views');

        return view('posts.show', ['post' => $post, 'related' => $post->related(3)]);
    }

    public function destroy(Post $post)
    {
        $this->authorize('delete', $post);
        $post->comments()->delete();
        $post->delete();

        return redirect()->route('posts.index')->with('status', 'Post removed');
    }

    public function feed()
    {
        $items = Cache::remember('posts.feed', 600, function () {
            return Post::published()->take(20)->get()->map(fn ($post) => [
                'title' => $post->title,
                'link' => route('posts.show', $post),
                'date' => $post->published_at->toRfc2822String(),
            ]);
        });

        return response()->view('posts.feed', ['items' => $items])->header('Content-Type', 'application/rss+xml');
    }
}
