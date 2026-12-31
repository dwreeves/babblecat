# `babblecat`

Towers of Babble assistant. Look up words, levels, semantic bonuses, etc.

[**Web version available here.**](https://dwreeves.github.io/babblecat/)

`babblecat` as in **Babble Cat**alog.

100% AI slop (except for this README).

![](docs/search.svg)

![](docs/level.svg)

![](docs/rack.svg)


## Background

I played the game nice and honestly until I hit `OVERADJUSTMENT` (it's required to get mastery on `HYPEREFFICIENCY`).
I got so mad at the level's ridiculous restrictions that I had AI whip this up for me.
The funniest part is I still lost 2 times even with this thing.

I swore to never use this thing again after beating `OVERADJUSTMENT`.

I deliberately do not read from game state to set the rack.
You should feel some pain and shame using this thing.

## Installation

Requires Cargo

```shell
git clone git@github.com:dwreeves/babblecat
cd babblecat
cargo install --path .
babblecat
```

## Todo

So, I feel bad for having made what is essentially a cheating device just to get through one painful level.
Not that this is hard to make or unleashing anything upon the world that cannot be mostly one-shot by AI, but still!

I actually am very interested in getting better at anagram style games, not just this but Scrabble and the GamePigeon word games.
So I intend on making a "practice" mode:

```shell
babblecat practice
```

Even though I have taken up to reading books these days, I still find it surprisingly difficult to come up with more than a small subset of the words available given some rack;
using this tool has really illustrated that I have a hard time finding even somewhat common words above 6 letters.

It would be really cool I had a practice mode that not only let me practice anagrams, but also told me specifically what prefixes, suffixes, etc. I am missing.

## Credits

This code base was built/slopped by Daniel Reeves with Claude Code.

Favicon for web page used with CC Attribution License: https://www.svgrepo.com/svg/525263/cat

Towers of Babble is a copyright of Everybody House Games, LLC. This project is unaffiliated with Everybody House Games, LLC.
