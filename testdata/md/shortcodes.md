+++
title = "Shortcodes"
date = 2026-12-09T10:00:00+08:00
draft = false
[taxonomies]
tags = ["a_b", "c"]
+++

Intro with a {{< ref "posts/other_post.md" >}} and *emphasis*.

<!--more-->

{{< figure src="/images/a_b.png" alt="A <b> picture" >}}

{{% notice info %}}
Some *notice* text.
{{% /notice %}}

See [the other post]({{< ref "posts/other.md" >}}) and {{<x>}} too.

{% post_link hello-world 'Hello' %}

{% blockquote Someone %}
Quoted words.
{% endblockquote %}

Zola: {{ youtube(id="dQw4w9WgXcQ", autoplay=true) }} and `{{ code }}` stays code.

<!-- more -->

Liquid {{ site.url | append: "/x_y" }} output.
