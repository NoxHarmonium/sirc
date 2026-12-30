# SIRCNET protocol

What the access cartridge and the service emulator say to each other. It is precise enough to build either from.
The design it follows is [issue 852](https://github.com/NoxHarmonium/sirc/issues/852), revision 2. Where the design
left a detail open, this document chooses one. Text marked _(lore)_ is a placeholder.

The emulator is both the modem and the service at the far end of the line.

## The line

- Port 2 (serial channel B), **2400 baud**, 8N1. The cartridge sets bit 0 of `PORT_MODE` and keeps request-to-send set.
- There are no carrier, ring or clear-to-send wires. Everything the modem says arrives in the data.
- Receive on IRQ2 into a ring buffer of at least 256 bytes: the hardware holds only 4 characters.
- In the simulator, start the emulator first, then run the console with `--serial-b tcp-connect:127.0.0.1:1994`.
  The simulator makes the connection once, so hanging up does not close it: the modem stays on the line.

Numbers of more than one byte are **big endian**.

## Modem

The modem starts in **command mode**, with echo on and no call.

A command is `AT`, then any commands, then CR (13). LF is ignored, letters may be either case, spaces are ignored and
BS (8) rubs out. Whatever comes before `AT` is ignored, so the tail of a packet sent after a call ended does not spoil
the next command. An unknown command, or more than 40 characters from `AT` on, is answered `ERROR`.

| Command | Meaning | Reply |
| --- | --- | --- |
| `AT` | Is anyone there? | `OK` |
| `ATZ` | Reset: hang up, echo on | `OK` |
| `ATE0`, `ATE1` | Echo off, on (`ATE` is `ATE0`) | `OK` |
| `ATV1` | Word replies (the only kind; `ATV0` is `ERROR`) | `OK` |
| `ATS0=n` | Auto-answer. Accepted; SIRCNET never rings | `OK` |
| `ATH`, `ATH0` | Hang up (also `OK` with no call) | `OK` |
| `ATA` | Answer. Nothing is ringing | `NO CARRIER` |
| `ATO` | Return to the call | `CONNECT 2400`, or `NO CARRIER` with no call |
| `ATDT number`, `ATDP number` | Dial by tone or pulse. Must be last on the line | see below |

Several may share a line (`ATE0V1`), but `ATA` and `ATO` must be last, and `ATS0=` needs a digit after it. `ATDT` or `ATDP` during a call is `ERROR`.

Each reply is CR LF, the text, CR LF. The texts are `OK`, `ERROR`, `CONNECT 2400`, `NO CARRIER`, `BUSY`, `NO DIALTONE`,
`NO ANSWER` and `RING`.

**Dialling.** Only the digits of the number are compared. SIRCNET is `555-7472` (`555-SIRC`) _(lore)_. After a few seconds of
"dialling and training" the reply is `CONNECT 2400` and the modem is in **data mode**. Any other number gives
`NO ANSWER`. A character sent while dialling stops the call with `NO CARRIER`, except LF, so a command may end CR LF.

**Escape.** In data mode, at least 1 s of silence, then `+++` with less than 1 s between the characters, then 1 s of
silence, returns to command mode with `OK`. The call stays up.

**A call that ends** (dropped, or ended by the service) puts the modem in command mode and sends `NO CARRIER`. The modem
does this only between packets: CR LF `NO CARRIER` CR LF never cuts into one.

**At start** the cartridge sends `AT`. With no `OK` it sends `+++` (with the silences) then `ATH`, in case the console
was reset during a call, and tries `AT` again. Then `ATE0`.

## Packets

Data mode carries packets. Bytes outside a packet are ignored.

| Bytes | Field |
| --- | --- |
| 1 | SYN, `0x16` |
| 1 | SOH, `0x01` |
| 1 | type. Bit 7 is **more**: another fragment of this message follows |
| 1 | seq |
| 1 | len, 0 to 128 |
| len | payload |
| 2 | CRC-16 of type, seq, len and payload (XMODEM: polynomial `0x1021`, start 0, high byte first) |

A **message** is the payloads of one or more data packets of the same type joined together. Every fragment but the
last has the more bit set.

**Acknowledgement.** `ACK` (type `0x70`) and `NAK` (type `0x71`) are packets with len 0, whose seq is the data packet's.
ACK and NAK are never acknowledged. Stop and wait: send one data packet, then wait for its ACK. An ACK with another seq,
or when none is awaited, is ignored. A NAK while one is awaited has the packet sent again whatever its seq, which may be
the byte that was damaged.

An ACK or NAK with a payload, or with the more bit, is ignored.

A receiver also sends `NAK` for a new data packet that cannot be part of a message, and keeps what it has: an empty
fragment with the more bit, a fragment of another type than the message so far, or one that takes the message past the
longest it allows (the service allows 4,096 bytes).

**Sequence numbers.** Each side starts at 0 on each call and adds 1 (mod 256) for each new data packet; a packet sent
again keeps its number. A receiver takes a data packet in this order:

1. Bad CRC or len: drop it and follow the errors below.
2. The same seq as the last packet accepted: send ACK again and drop it. It acknowledges nothing and starts no reply.
3. Any other seq: send ACK and accept it. It need not be one more than the last, because a sender that gives a message
   up has used numbers the receiver may never have seen.

**Errors.**

| Event | What the receiver or sender does |
| --- | --- |
| Bad CRC or len over 128 | Receiver drops the packet and sends `NAK` |
| A packet stalls for 1 s part way | Receiver drops it and sends `NAK` (seq 0 if it had not arrived) |
| `NAK` | Sender sends the packet again at once |
| No ACK or NAK for 5 s after the packet has gone | Sender sends it again |
| Sent 4 times with no ACK | "The line is too noisy": hang up |
| Request acknowledged, then 25 s with no new fragment of the reply | Cartridge gives the call up (`+++`, `ATH`) and offers to redial |

A framing error or overrun needs no handling of its own: the packet it spoils fails its CRC or stalls. The 25 s starts
when the request is acknowledged, and again with each new fragment accepted. It is what finds a service that has gone,
since the port has no way to say so.

**Turns.** The cartridge sends a request, then receives the reply. It sends no new request until the reply is complete.

- If a **newly accepted** data packet arrives while the cartridge waits for the ACK of the **last** fragment of its
  request, the ACK was lost: the request arrived. A repeat of the last reply does not count (step 2 above).
- If the service gets a new request while still sending a reply, it gives up the old reply and answers the new one.

**Looking for `NO CARRIER`.** Look only outside packets, for CR LF `NO CARRIER` CR LF. A download can hold those bytes,
and the modem never sends them inside a packet. Should a damaged len byte make a receiver swallow them, the 25 s limit
ends the call.

**Sizes.** A fragment with the more bit is never empty. The longest request is 652 bytes (a full NEWTOPIC) and the
longest reply 16,394 (the largest FILE).

## Messages

`str` is a length byte then that many ASCII characters (32 to 126). `face` is 6 bytes, each 0 to 7: head shape, skin,
hair, eyes, mouth, accessory. `lines` is a count byte then that many `str` of at most 30 characters.

| Type | From | Name |
| --- | --- | --- |
| `0x01` | cartridge | HELLO |
| `0x02` | cartridge | PROFILE |
| `0x03` | cartridge | LIST |
| `0x04` | cartridge | READ |
| `0x05` | cartridge | NEWTOPIC |
| `0x06` | cartridge | POST |
| `0x07` | cartridge | FETCH |
| `0x08` | cartridge | BYE |
| `0x41` | service | WELCOME |
| `0x42` | service | RESULT |
| `0x43` | service | ITEMS |
| `0x44` | service | POSTS |
| `0x45` | service | TEXT |
| `0x46` | service | FILE |
| `0x47` | service | GOODBYE |

The protocol version is **1**. HELLO comes first on every call.

### HELLO → WELCOME

| HELLO | | WELCOME | |
| --- | --- | --- | --- |
| u8 | protocol version | u8 | protocol version |
| u8 | cartridge major version | u16 | year, always 1994 |
| u8 | cartridge minor version | u8 | month, 1 to 12 |
| u32 | member ID, 0 to 99999999 | u8 | day |
| | | u8 | hour, 0 to 23 |
| | | u8 | minute |
| | | u8 | 1 if the ID is known, else 0 |
| | | str | handle (empty if not known) |
| | | face | zeros if not known |

The month, day and time are your computer's. 29 February becomes the 28th.

The member ID is 8 decimal digits, made at random by the cartridge on first start and kept in save memory. The
surviving cartridge's previous owner is known to the service as ID `19930001`, handle `OWNER` _(lore)_.

### PROFILE → RESULT

`str` handle (1 to 8 characters, no space at either end), `face`. Registers the ID, or changes its profile. Handles are
unique, ignoring case.

### RESULT

| Bytes | Field |
| --- | --- |
| u8 | type of the request answered |
| u8 | status |
| u16 | number of the new topic or post, else 0 |

| Status | Meaning |
| --- | --- |
| 0 | Done |
| 1 | Handle taken |
| 2 | Bad field (handle, title, text or face) |
| 3 | Not found |
| 4 | Send HELLO first |
| 5 | Register with PROFILE first (needed to post) |
| 6 | Full |
| 7 | Bad request (unknown type, wrong length, wrong version) |

A request that cannot be answered in its own way gets a RESULT.

### LIST → ITEMS

LIST: `u8` kind, `u16` board (0 unless kind is 1), `u16` start (first item wanted, from 0), `u8` count (most wanted). A
count of 0 means 1, and at most 20 items come back. A start at or past the end gives none, with the total.

| Kind | List | Item id | Item extra |
| --- | --- | --- | --- |
| 0 | boards | board | number of topics |
| 1 | topics of a board, newest activity first | topic | number of posts |
| 2 | world news headlines, newest first | story | date: month in the high byte, day in the low |
| 3 | SIRCNET news and tips, newest first | page | date, as above |
| 4 | downloads | download | size in bytes |

ITEMS: `u8` kind, `u16` board, `u16` start, `u16` total items in the list, `u8` n, then n times `u16` id, `u16` extra,
`str` title (at most 24).

The boards are 1 General, 2 Games, 3 Help, 4 Buy and swap.

### READ → POSTS or TEXT

READ: `u8` what (0 topic, 1 world news story, 2 SIRCNET page), `u16` id, `u16` start, `u8` count. For a topic, start
and count are in posts, from 0. Otherwise they are in lines. A count of 0 means 1; at most 8 posts or 64 lines come
back, and a start at or past the end gives none. Posts are oldest first, and the one that opened the topic is number 1.

At 2400 baud 8 long posts take about 24 s to arrive and a 16 KB download over a minute. Ask for about a screenful and
show each record as it completes.

POSTS: `u16` topic, `u16` start, `u16` total posts, `str` title, `u8` n, then n times: `u16` post number (from 1),
`str` handle, `face`, `u8` month, `u8` day, `lines`.

TEXT: `u8` what, `u16` id, `u16` start, `u16` total lines, `str` title, `lines`.

### NEWTOPIC and POST → RESULT

| NEWTOPIC | | POST | |
| --- | --- | --- | --- |
| u32 | submission ID | u32 | submission ID |
| u16 | board | u16 | topic |
| str | title, 1 to 24 | lines | 1 to 20 |
| lines | 1 to 20 | | |

The **submission ID** is the cartridge's own count, one higher for each new topic or post, never 0. (It is not the post
number, which is a post's place in its topic.) The cartridge keeps it in save memory with the unsent or unconfirmed
message, and uses the same one until a RESULT arrives.

The service remembers what has succeeded, across calls and restarts, for each member ID and submission ID. A repeat is
a request of the same type with the same member ID, submission ID, board or topic, title and lines: nothing is added,
and the first RESULT is sent again. The same ID with anything different is a new submission and is posted, because a
save that was lost or restored sets the count back.

RESULT holds the topic for NEWTOPIC and the post number within the topic for POST.

### FETCH → FILE

FETCH: `u16` download id. FILE: `u16` id, `u32` size, size bytes, `u32` CRC-32 of those bytes (the zlib one). A FILE
is longer than a packet as a rule: use the more bit to take it a piece at a time.

A download is at most **16,384 bytes**, which leaves a save copy of 32 KB room for one and the rest of the save. If the
CRC-32 is wrong, keep none of it, and offer to fetch it again.

### BYE → GOODBYE

Both are empty. After the cartridge acknowledges GOODBYE (or the retries run out), the service ends the call, and the
modem sends `NO CARRIER`.

## Worked examples

The start of a call from member `12345678`, not yet registered, at 13:05 on 9 July. Bytes are in hexadecimal.

| From | Bytes | |
| --- | --- | --- |
| cartridge | `16 01 01 00 07 01 01 00 00 BC 61 4E 4F 13` | HELLO, seq 0 |
| service | `16 01 70 00 00 D8 08` | ACK 0 |
| service | `16 01 41 00 0F 01 07 CA 07 09 0D 05 00 00 00 00 00 00 00 00 4F D9` | WELCOME, its own seq 0 |
| cartridge | `16 01 70 00 00 D8 08` | ACK 0 |
| cartridge | `16 01 03 01 06 03 00 00 00 00 14 57 E7` | LIST the news and tips, seq 1 |
| service | `16 01 70 01 00 EB 39` | ACK 1 |

The first fragment of a longer message has the more bit set in its type: a FILE (`46`) starts `16 01 C6`.
