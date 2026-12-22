/* The plugin ABI of Friends of Duty (docs/MODS.md). Made from crates/fod-plugin/src/abi.rs. */

#ifndef FOD_PLUGIN_H
#define FOD_PLUGIN_H

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

/* Before the plugin's own load function: `FOD_EXPORT int32_t fod_plugin_load(const FodApi *api, FodMod *me)`. */
#ifdef __cplusplus
#define FOD_C extern "C"
#else
#define FOD_C
#endif
#ifdef _WIN32
#define FOD_EXPORT FOD_C __declspec(dllexport)
#else
#define FOD_EXPORT FOD_C __attribute__((visibility("default")))
#endif

/**
 * The version of the whole. It changes only if something here had to be broken.
 */
#define FOD_ABI 1

/**
 * Where no entity is meant.
 */
#define FOD_NOBODY -1

/**
 * The number of the map itself, as an entity.
 */
#define FOD_WORLD 1022

/**
 * In `RoomInfo::flags`: nobody more may enter; there is no place; it is not to be found. The game has flags of its
 * own beside these.
 */
#define FOD_ROOM_CLOSED 1073741824

#define FOD_ROOM_FULL 536870912

#define FOD_ROOM_HIDDEN 268435456

/**
 * `ScoreAsk::kind`: the player's score, to keep.
 */
#define FodSCORE_RECORD 0

/**
 * `ScoreAsk::kind`: rows from a place on.
 */
#define FodSCORE_RANGE 1

/**
 * `ScoreAsk::kind`: the rows of some players.
 */
#define FodSCORE_PLAYERS 2

/**
 * `ScoreAnswer::kind`: the score is kept, and `number` is the player's rank.
 */
#define FodSCORE_RECORDED 0

/**
 * `ScoreAnswer::kind`: `rows` rows, and `number` is how many players the board has. For `SCORE_PLAYERS`, one row
 * for each name asked for, in that order.
 */
#define FodSCORE_ROWS 1

/**
 * `ScoreAnswer::kind`: it could not be had (the leaderboards cannot be reached, or the player is not signed in).
 */
#define FodSCORE_FAILED 2

/**
 * How much a line in the log matters.
 */
enum FodLevel
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    FOD_LEVEL_INFO = 0,
    FOD_LEVEL_WARNING = 1,
    FOD_LEVEL_ERROR = 2,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodLevel FodLevel;
#else
typedef uint32_t FodLevel;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * When an event's callback is called.
 */
enum FodPhase
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    /**
     * Before the game does it. What the event says can be changed, and `cancel` keeps it from happening.
     */
    FOD_PHASE_BEFORE = 0,
    /**
     * When it is done, with what came of it. Not if it was cancelled.
     */
    FOD_PHASE_AFTER = 1,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodPhase FodPhase;
#else
typedef uint32_t FodPhase;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * The kinds of events. The name of each one's structure is in its comment.
 */
enum FodEventKind
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    /**
     * `ServerFrame`: the world moves one step.
     */
    FOD_EVENT_KIND_SERVER_FRAME = 1,
    /**
     * `MapStart`: a map is set up. Before: nothing is there yet. After: everything is.
     */
    FOD_EVENT_KIND_MAP_START = 2,
    /**
     * `MapEnd`: a map is taken down.
     */
    FOD_EVENT_KIND_MAP_END = 3,
    /**
     * `PlayerNote`: somebody joins. These three cannot be cancelled.
     */
    FOD_EVENT_KIND_PLAYER_CONNECT = 10,
    /**
     * `PlayerNote`: they have loaded the map and are in the match.
     */
    FOD_EVENT_KIND_PLAYER_BEGIN = 11,
    /**
     * `PlayerNote`: they leave.
     */
    FOD_EVENT_KIND_PLAYER_DISCONNECT = 12,
    /**
     * `PlayerSpawn`
     */
    FOD_EVENT_KIND_PLAYER_SPAWN = 13,
    /**
     * `Damage`: a player is hurt.
     */
    FOD_EVENT_KIND_PLAYER_DAMAGE = 14,
    /**
     * `Damage`: a player is killed by it. This cannot be cancelled: lessen the damage in `PlayerDamage`.
     */
    FOD_EVENT_KIND_PLAYER_KILLED = 15,
    /**
     * `Damage`: something that is no player is hurt.
     */
    FOD_EVENT_KIND_ENTITY_DAMAGE = 16,
    /**
     * `PlayerThink`: what a player's controls say arrives.
     */
    FOD_EVENT_KIND_PLAYER_THINK = 17,
    /**
     * `Chat`
     */
    FOD_EVENT_KIND_CHAT = 18,
    /**
     * `PlayerCommand`: a word a player's game sends, as in "kill" or "menuresponse ...".
     */
    FOD_EVENT_KIND_PLAYER_COMMAND = 19,
    /**
     * `Move`: the whole of one step.
     */
    FOD_EVENT_KIND_MOVE = 30,
    /**
     * `MoveSpeed`: how fast a player may go in this step.
     */
    FOD_EVENT_KIND_MOVE_SPEED = 31,
    /**
     * `Jump`
     */
    FOD_EVENT_KIND_JUMP = 32,
    /**
     * `Animation`: which animation the player's body shows.
     */
    FOD_EVENT_KIND_ANIMATION = 33,
    /**
     * `Fire`: a weapon goes off: a shot, a grenade or a rocket leaving. A blow is `Melee`.
     */
    FOD_EVENT_KIND_FIRE = 40,
    /**
     * `Bullet`: one bullet flies. After: where it went and what it hit.
     */
    FOD_EVENT_KIND_BULLET = 41,
    /**
     * `Melee`: a blow lands or misses.
     */
    FOD_EVENT_KIND_MELEE = 42,
    /**
     * `Launch`: a grenade or a rocket starts to fly.
     */
    FOD_EVENT_KIND_LAUNCH = 43,
    /**
     * `Explosion`: everything near is hurt.
     */
    FOD_EVENT_KIND_EXPLOSION = 44,
    /**
     * `Notify`: a script is told that something happened. This cannot be cancelled.
     */
    FOD_EVENT_KIND_NOTIFY = 50,
    /**
     * `Frame`: one picture is made.
     */
    FOD_EVENT_KIND_FRAME = 60,
    /**
     * `View`: from where and how the player sees. Only after.
     */
    FOD_EVENT_KIND_VIEW = 61,
    /**
     * `ViewWeapon`: where the weapon in the player's hands is.
     */
    FOD_EVENT_KIND_VIEW_WEAPON = 62,
    /**
     * `Frame`: the moment to add things to the world's picture with `Scene`.
     */
    FOD_EVENT_KIND_SCENE_DRAW = 63,
    /**
     * `Frame`: everything flat that lies over the world. Draw with `Screen` after it, or cancel it and draw it all.
     */
    FOD_EVENT_KIND_HUD_DRAW = 64,
    /**
     * `HudPart`: one part of it. Some are asked about even when they have nothing to show.
     */
    FOD_EVENT_KIND_HUD_PART = 65,
    /**
     * `EntityEvent`: something about an entity is shown or heard: a step, a landing, a shot, a hit.
     */
    FOD_EVENT_KIND_ENTITY_EVENT = 66,
    /**
     * `Message`: a line of text appears for the player.
     */
    FOD_EVENT_KIND_MESSAGE = 67,
    /**
     * `ServerCommand`: a word from the host arrives. Told only before.
     */
    FOD_EVENT_KIND_SERVER_COMMAND = 68,
    /**
     * `Sound`
     */
    FOD_EVENT_KIND_SOUND = 69,
    /**
     * `Menu`: a menu opens.
     */
    FOD_EVENT_KIND_MENU_OPEN = 80,
    /**
     * `Menu`: a menu closed. Told only after, at the game's next turn.
     */
    FOD_EVENT_KIND_MENU_CLOSE = 81,
    /**
     * `Frame`: the menus are drawn. Draw with `Screen` after it.
     */
    FOD_EVENT_KIND_MENU_DRAW = 82,
    /**
     * `Key`
     */
    FOD_EVENT_KIND_KEY = 83,
    /**
     * `FileRead`: the game reads a whole file at once: menus, settings, shaders, tables. After: its contents can be
     * changed. Scripts, weapons, maps, models, sounds and pictures are read in pieces and are not told of; for those
     * there is `Files::replace`.
     */
    FOD_EVENT_KIND_FILE_READ = 90,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodEventKind FodEventKind;
#else
typedef uint32_t FodEventKind;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * Which game runs a step of moving.
 */
enum FodSide
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    /**
     * The host's, for everybody.
     */
    FOD_SIDE_SERVER = 0,
    /**
     * The player's own, ahead of the host's.
     */
    FOD_SIDE_CLIENT = 1,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodSide FodSide;
#else
typedef uint32_t FodSide;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * Where on the body something hit.
 */
enum FodHitLocation
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    FOD_HIT_LOCATION_NONE = 0,
    FOD_HIT_LOCATION_HELMET = 1,
    FOD_HIT_LOCATION_HEAD = 2,
    FOD_HIT_LOCATION_NECK = 3,
    FOD_HIT_LOCATION_TORSO_UPPER = 4,
    FOD_HIT_LOCATION_TORSO_LOWER = 5,
    FOD_HIT_LOCATION_RIGHT_ARM_UPPER = 6,
    FOD_HIT_LOCATION_LEFT_ARM_UPPER = 7,
    FOD_HIT_LOCATION_RIGHT_ARM_LOWER = 8,
    FOD_HIT_LOCATION_LEFT_ARM_LOWER = 9,
    FOD_HIT_LOCATION_RIGHT_HAND = 10,
    FOD_HIT_LOCATION_LEFT_HAND = 11,
    FOD_HIT_LOCATION_RIGHT_LEG_UPPER = 12,
    FOD_HIT_LOCATION_LEFT_LEG_UPPER = 13,
    /**
     * The knee and what is below it.
     */
    FOD_HIT_LOCATION_RIGHT_LEG_LOWER = 14,
    /**
     * The knee and what is below it.
     */
    FOD_HIT_LOCATION_LEFT_LEG_LOWER = 15,
    FOD_HIT_LOCATION_RIGHT_FOOT = 16,
    FOD_HIT_LOCATION_LEFT_FOOT = 17,
    FOD_HIT_LOCATION_GUN = 18,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodHitLocation FodHitLocation;
#else
typedef uint32_t FodHitLocation;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * What a player holds down. `Mod1` and `Mod2` mean nothing to the game: they are for mods, and travel to the host with
 * the others.
 */
enum FodButton
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    FOD_BUTTON_ATTACK = 1,
    /**
     * Aims down the sight.
     */
    FOD_BUTTON_AIM = 2,
    FOD_BUTTON_USE = 4,
    FOD_BUTTON_MELEE = 8,
    FOD_BUTTON_RELOAD = 16,
    FOD_BUTTON_CROUCH = 32,
    FOD_BUTTON_PRONE = 64,
    FOD_BUTTON_LEAN_LEFT = 128,
    FOD_BUTTON_LEAN_RIGHT = 256,
    FOD_BUTTON_JUMP = 512,
    FOD_BUTTON_MOD1 = 65536,
    FOD_BUTTON_MOD2 = 131072,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodButton FodButton;
#else
typedef uint32_t FodButton;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * How a player stands.
 */
enum FodStance
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    FOD_STANCE_STAND = 0,
    FOD_STANCE_CROUCH = 1,
    FOD_STANCE_PRONE = 2,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodStance FodStance;
#else
typedef uint32_t FodStance;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * The parts of what lies over the world.
 */
enum FodPart
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    FOD_PART_CROSSHAIR = 1,
    /**
     * The names of players that are aimed at.
     */
    FOD_PART_NAMES = 2,
    /**
     * What is drawn when a scope is before the eye.
     */
    FOD_PART_SCOPE = 3,
    /**
     * Health, ammunition, the compass and the stance: the menu file `hud.menu`.
     */
    FOD_PART_PANEL = 4,
    /**
     * What the scripts have put there.
     */
    FOD_PART_SCRIPT_ELEMENTS = 5,
    /**
     * The marks of a hit's direction.
     */
    FOD_PART_DAMAGE_MARKS = 6,
    FOD_PART_SCORES = 7,
    /**
     * The lines the players write to each other.
     */
    FOD_PART_CHAT = 8,
    /**
     * One of the pieces inside `Panel`, by its number in the menu file, from here on.
     */
    FOD_PART_PIECE = 1000,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodPart FodPart;
#else
typedef uint32_t FodPart;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * Where a message appears.
 */
enum FodMessagePlace
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    /**
     * Small lines, one below the other.
     */
    FOD_MESSAGE_PLACE_LINES = 0,
    /**
     * Large, in the middle.
     */
    FOD_MESSAGE_PLACE_BOLD = 1,
    /**
     * Who killed whom.
     */
    FOD_MESSAGE_PLACE_KILLS = 2,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodMessagePlace FodMessagePlace;
#else
typedef uint32_t FodMessagePlace;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * Something an entity is known by. The kind of value comes first: whole number, real number, vector or text.
 */
enum FodEntityField
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    /**
     * Whole number.
     */
    FOD_ENTITY_FIELD_HEALTH = 1,
    /**
     * Whole number: 1 if it can be hurt.
     */
    FOD_ENTITY_FIELD_CAN_BE_HURT = 2,
    /**
     * Vector.
     */
    FOD_ENTITY_FIELD_ORIGIN = 3,
    /**
     * Vector.
     */
    FOD_ENTITY_FIELD_ANGLES = 4,
    /**
     * Vector: its smallest corner, from the origin.
     */
    FOD_ENTITY_FIELD_MINS = 5,
    /**
     * Vector: its largest corner.
     */
    FOD_ENTITY_FIELD_MAXS = 6,
    /**
     * Text.
     */
    FOD_ENTITY_FIELD_CLASS_NAME = 7,
    /**
     * Text.
     */
    FOD_ENTITY_FIELD_TARGET_NAME = 8,
    /**
     * Text: its model, as in `xmodel/crate_misc1`.
     */
    FOD_ENTITY_FIELD_MODEL = 9,
    /**
     * Whole number: what it is made of, as bits, for traces.
     */
    FOD_ENTITY_FIELD_CONTENTS = 10,
    /**
     * Whole number: what stands behind it: the one that threw a grenade.
     */
    FOD_ENTITY_FIELD_OWNER = 11,
    /**
     * Whole number: the game's own for what kind of thing it is.
     */
    FOD_ENTITY_FIELD_TYPE = 12,
    /**
     * Whole number: at which time of the match's clock it does something next.
     */
    FOD_ENTITY_FIELD_NEXT_THINK = 13,
    /**
     * Whole number.
     */
    FOD_ENTITY_FIELD_SPAWN_FLAGS = 14,
    /**
     * Text.
     */
    FOD_ENTITY_FIELD_TARGET = 15,
    /**
     * Whole number: bits of its state everybody is told of.
     */
    FOD_ENTITY_FIELD_FLAGS = 16,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodEntityField FodEntityField;
#else
typedef uint32_t FodEntityField;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * Something a player's state has, on the host and, for its own player, on each computer.
 */
enum FodStateField
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    /**
     * Vector.
     */
    FOD_STATE_FIELD_ORIGIN = 1,
    /**
     * Vector: units a second.
     */
    FOD_STATE_FIELD_VELOCITY = 2,
    /**
     * Vector: where they look, in degrees.
     */
    FOD_STATE_FIELD_VIEW_ANGLES = 3,
    /**
     * Whole number.
     */
    FOD_STATE_FIELD_HEALTH = 4,
    /**
     * Whole number: the health a player begins with.
     */
    FOD_STATE_FIELD_MAX_HEALTH = 5,
    /**
     * Whole number: units a second when standing.
     */
    FOD_STATE_FIELD_SPEED = 6,
    /**
     * Whole number: how fast things fall.
     */
    FOD_STATE_FIELD_GRAVITY = 7,
    /**
     * Whole number.
     */
    FOD_STATE_FIELD_WEAPON = 8,
    /**
     * Whole number: what the weapon is doing, by the game's own.
     */
    FOD_STATE_FIELD_WEAPON_STATE = 9,
    /**
     * Whole number: for how many more milliseconds.
     */
    FOD_STATE_FIELD_WEAPON_TIME = 10,
    /**
     * Real number: how far the weapon is raised to the eye, from 0 to 1.
     */
    FOD_STATE_FIELD_AIM = 11,
    /**
     * Real number: how high the eye is.
     */
    FOD_STATE_FIELD_VIEW_HEIGHT = 12,
    /**
     * Whole number: `Stance`.
     */
    FOD_STATE_FIELD_STANCE = 13,
    /**
     * Whole number: what they stand on, or -1.
     */
    FOD_STATE_FIELD_GROUND = 14,
    /**
     * Real number: how far they lean, from -1 to 1.
     */
    FOD_STATE_FIELD_LEAN = 15,
    /**
     * Whole number: the animation of the legs.
     */
    FOD_STATE_FIELD_LEGS_ANIMATION = 16,
    /**
     * Whole number: the animation of the body.
     */
    FOD_STATE_FIELD_BODY_ANIMATION = 17,
    /**
     * Whole number: how they move: 0 as usual, others for the dead, for those who watch and so on.
     */
    FOD_STATE_FIELD_MOVE_TYPE = 18,
    /**
     * Whole number: bits of how they move.
     */
    FOD_STATE_FIELD_MOVE_FLAGS = 19,
    /**
     * Whole number: bits everybody is told of.
     */
    FOD_STATE_FIELD_FLAGS = 20,
    /**
     * Real number: how wide their shots spread now, from 0 to 255.
     */
    FOD_STATE_FIELD_SPREAD = 21,
    /**
     * Whole number: whose state it is. When they watch somebody else, that one's.
     */
    FOD_STATE_FIELD_PLAYER = 22,
    /**
     * Vector: what the game adds to their controls' angles, in degrees.
     */
    FOD_STATE_FIELD_ADDED_ANGLES = 23,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodStateField FodStateField;
#else
typedef uint32_t FodStateField;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * What kind of thing a script gave.
 */
enum FodScriptType
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    FOD_SCRIPT_TYPE_UNDEFINED = 0,
    FOD_SCRIPT_TYPE_INT = 1,
    FOD_SCRIPT_TYPE_FLOAT = 2,
    FOD_SCRIPT_TYPE_TEXT = 3,
    FOD_SCRIPT_TYPE_VECTOR = 4,
    FOD_SCRIPT_TYPE_ENTITY = 5,
    /**
     * Something else: an array, a function.
     */
    FOD_SCRIPT_TYPE_OTHER = 6,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodScriptType FodScriptType;
#else
typedef uint32_t FodScriptType;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * How a text is set.
 */
enum FodAlign
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    FOD_ALIGN_LEFT = 0,
    FOD_ALIGN_MIDDLE = 1,
    FOD_ALIGN_RIGHT = 2,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodAlign FodAlign;
#else
typedef uint32_t FodAlign;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * What a provider does with a datagram that came (`Provider::inbound`).
 */
enum FodInbound
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
    /**
     * The game reads it as it is.
     */
    FOD_INBOUND_PASS = 0,
    /**
     * The provider keeps it: the game never sees it.
     */
    FOD_INBOUND_TAKEN = 1,
    /**
     * The game reads the datagram the provider wrote in its place.
     */
    FOD_INBOUND_GIVE = 2,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum FodInbound FodInbound;
#else
typedef uint32_t FodInbound;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * One loaded plugin, as the game knows it.
 */
typedef struct FodMod {
    uint8_t _private[0];
} FodMod;

/**
 * The plugin itself.
 */
typedef struct FodCore {
    uint32_t size;
    /**
     * Writes a line to the game's log. `level` is a `Level`.
     */
    void (*log)(struct FodMod *me, uint32_t level, const char *text);
    /**
     * Says why the plugin cannot be used, before it gives 0 from its load function.
     */
    void (*fail)(struct FodMod *me, const char *text);
    /**
     * The folder the mod is in.
     */
    uint32_t (*folder)(struct FodMod *me, char *out, uint32_t size);
    /**
     * A folder of the mod's own to write to, which exists.
     */
    uint32_t (*data_folder)(struct FodMod *me, char *out, uint32_t size);
    /**
     * The player's choice for an option in `mod.json`: a number, or 1 and 0 for a switch.
     */
    int32_t (*option_number)(struct FodMod *me, const char *id, double *out);
    /**
     * The player's choice for an option that is a text.
     */
    uint32_t (*option_text)(struct FodMod *me, const char *id, char *out, uint32_t size);
    /**
     * Milliseconds since the program started, with parts of them.
     */
    double (*clock)(void);
    /**
     * Whether the mod `id` is in use.
     */
    int32_t (*has_mod)(const char *id);
    /**
     * Offers a table of the plugin's own to other plugins, for as long as the program runs.
     */
    int32_t (*offer)(struct FodMod *me, const char *name, uint32_t version, const void *table);
    /**
     * A table another plugin offers, or null. The version must be the same.
     */
    const void *(*find)(const char *name, uint32_t version);
    /**
     * Has `work` done on the game's main thread in its next turn. The one function that any thread may call.
     */
    void (*later)(struct FodMod *me, void (*work)(void*), void *user);
} FodCore;

/**
 * Something given to or by a function of the game.
 */
typedef struct FodValue {
    /**
     * 0: a whole number or an address, in `whole`. 1: a number with a fraction, in `real`.
     */
    uint32_t kind;
    int64_t whole;
    double real;
} FodValue;

/**
 * The game's own memory and functions. Addresses are the console's, numbers lie in memory highest byte first; these
 * functions turn them round. An address where nothing is ends the game with a report.
 */
typedef struct FodMemory {
    uint32_t size;
    /**
     * The byte at the console's address 0.
     */
    uint8_t *(*start)(void);
    uint8_t (*get_u8)(uint32_t at);
    uint16_t (*get_u16)(uint32_t at);
    uint32_t (*get_u32)(uint32_t at);
    float (*get_f32)(uint32_t at);
    uint32_t (*get_text)(uint32_t at, char *out, uint32_t size);
    void (*set_u8)(uint32_t at, uint8_t value);
    void (*set_u16)(uint32_t at, uint16_t value);
    void (*set_u32)(uint32_t at, uint32_t value);
    void (*set_f32)(uint32_t at, float value);
    /**
     * Room of the plugin's own, all zero, for as long as the program runs.
     */
    uint32_t (*room)(uint32_t size);
    /**
     * The address of a function or a place the game's authors named, as in `G_Damage` (docs/MODS.md), or 0.
     */
    uint32_t (*address)(const char *name);
    /**
     * Calls a function of the game with up to 26 arguments. `result` may be null.
     */
    int32_t (*call)(uint32_t function, const struct FodValue *with, uint32_t count, struct FodValue *result);
} FodMemory;

/**
 * One call of a hooked function of the game.
 */
typedef struct FodCall {
    uint8_t _private[0];
} FodCall;

typedef void (*FodHookCallback)(struct FodCall *call, void *user);

/**
 * Any function of the game, for what no event tells.
 */
typedef struct FodHooks {
    uint32_t size;
    /**
     * Has `callback` called instead of the function at `function`. Higher priorities are asked first. Only while the
     * plugin is loaded.
     */
    int32_t (*add)(struct FodMod *me, uint32_t function, int32_t priority, FodHookCallback callback, void *user);
    /**
     * Runs the function itself, after the other hooks before it. Without this it does not run. The game may leave a
     * function without coming back: hold no lock meanwhile.
     */
    void (*next)(struct FodCall *call);
    /**
     * Whole numbers and addresses: `n` counts the arguments from 0, those with a fraction too. The first eight.
     */
    int64_t (*get_int)(struct FodCall *call, uint32_t n);
    void (*set_int)(struct FodCall *call, uint32_t n, int64_t value);
    /**
     * Numbers with a fraction: `n` counts only those, from 0.
     */
    double (*get_float)(struct FodCall *call, uint32_t n);
    void (*set_float)(struct FodCall *call, uint32_t n, double value);
    /**
     * What the function gave, after `next`; or what it is to give.
     */
    int64_t (*get_result)(struct FodCall *call);
    void (*set_result)(struct FodCall *call, int64_t value);
    double (*get_float_result)(struct FodCall *call);
    void (*set_float_result)(struct FodCall *call, double value);
    /**
     * Where the function was called from: the address the call comes back to, just after the instruction that made
     * it. So a mod can change what one place in the game gets, and leave the others alone.
     */
    uint32_t (*caller)(struct FodCall *call);
} FodHooks;

/**
 * How every event begins.
 */
typedef struct FodHead {
    /**
     * Of the whole event, in bytes.
     */
    uint32_t size;
    /**
     * Its `EventKind`.
     */
    uint32_t kind;
    /**
     * The `Phase`.
     */
    uint32_t phase;
    /**
     * Set to 1 in `Phase::Before` to keep it from happening. Those that would be asked after are not asked any more.
     */
    uint32_t cancel;
} FodHead;

/**
 * `event` points to the structure of its kind.
 */
typedef void (*FodEventCallback)(struct FodHead *event, void *user);

typedef struct FodEvents {
    uint32_t size;
    /**
     * Has `callback` called for each event of a kind (`EventKind`). Higher priorities are asked first. Only while the
     * plugin is loaded. Gives 0 for a kind this version does not know.
     */
    int32_t (*on)(struct FodMod *me,
                  uint32_t kind,
                  uint32_t phase,
                  int32_t priority,
                  FodEventCallback callback,
                  void *user);
} FodEvents;

/**
 * Something in the world, by its number. The first ones are the players: as many as `Players::limit` says.
 */
typedef int32_t FodEntity;

typedef struct FodVec3 {
    float x;
    float y;
    float z;
} FodVec3;

/**
 * The things in the world, on the host.
 */
typedef struct FodEntities {
    uint32_t size;
    /**
     * One more than the highest number in use.
     */
    int32_t (*count)(void);
    int32_t (*exists)(FodEntity entity);
    /**
     * Where the game keeps it, for `Memory`, or 0.
     */
    uint32_t (*address)(FodEntity entity);
    /**
     * Fields by `EntityField`.
     */
    int32_t (*get_int)(FodEntity entity, uint32_t field, int32_t *out);
    int32_t (*set_int)(FodEntity entity, uint32_t field, int32_t value);
    int32_t (*get_vec3)(FodEntity entity, uint32_t field, struct FodVec3 *out);
    int32_t (*set_vec3)(FodEntity entity, uint32_t field, struct FodVec3 value);
    uint32_t (*get_text)(FodEntity entity, uint32_t field, char *out, uint32_t size);
    int32_t (*set_text)(FodEntity entity, uint32_t field, const char *value);
    /**
     * A new thing in the world, with no kind and no model yet. `NOBODY` if there is no room.
     */
    FodEntity (*spawn)(struct FodVec3 origin);
    /**
     * Not for players.
     */
    int32_t (*remove)(FodEntity entity);
    /**
     * Tells the world that its place or size changed.
     */
    int32_t (*link)(FodEntity entity);
    /**
     * The next one after `from` whose class name is this, or `NOBODY`. Begin with `NOBODY`.
     */
    FodEntity (*find)(FodEntity from, const char *class_name);
} FodEntities;

/**
 * A weapon by its number, 0 for none.
 */
typedef int32_t FodWeapon;

/**
 * What a player's controls say for one step.
 */
typedef struct FodControls {
    /**
     * The match's clock.
     */
    int32_t time;
    /**
     * Bits of `Button`.
     */
    uint32_t buttons;
    FodWeapon weapon;
    /**
     * Where they look, in degrees: down, left, over.
     */
    struct FodVec3 angles;
    /**
     * From -127 to 127.
     */
    int32_t forward;
    int32_t right;
    int32_t up;
} FodControls;

typedef struct FodAmmo {
    /**
     * In the weapon.
     */
    int32_t clip;
    /**
     * Carried.
     */
    int32_t reserve;
} FodAmmo;

typedef struct FodPlayers {
    uint32_t size;
    /**
     * How many there can be.
     */
    int32_t (*limit)(void);
    /**
     * Whether this one is in the match, on the host.
     */
    int32_t (*playing)(FodEntity player);
    /**
     * The player at this computer, or `NOBODY`.
     */
    FodEntity (*local)(void);
    /**
     * Whether this computer hosts the match.
     */
    int32_t (*hosting)(void);
    uint32_t (*name)(FodEntity player, char *out, uint32_t size);
    /**
     * `allies`, `axis`, `spectator` or `none`.
     */
    uint32_t (*team)(FodEntity player, char *out, uint32_t size);
    int32_t (*score)(FodEntity player, int32_t *score, int32_t *deaths);
    int32_t (*set_score)(FodEntity player, int32_t score, int32_t deaths);
    /**
     * Where the host keeps a player's state, or 0.
     */
    uint32_t (*state)(FodEntity player);
    /**
     * Where this computer keeps its own player's, as it is ahead of the host, or 0.
     */
    uint32_t (*local_state)(void);
    /**
     * Fields of a state by `StateField`. `state` is what one of the two above gives, or an event.
     */
    int32_t (*state_get_int)(uint32_t state, uint32_t field, int32_t *out);
    int32_t (*state_set_int)(uint32_t state, uint32_t field, int32_t value);
    int32_t (*state_get_float)(uint32_t state, uint32_t field, float *out);
    int32_t (*state_set_float)(uint32_t state, uint32_t field, float value);
    int32_t (*state_get_vec3)(uint32_t state, uint32_t field, struct FodVec3 *out);
    int32_t (*state_set_vec3)(uint32_t state, uint32_t field, struct FodVec3 value);
    int32_t (*controls)(FodEntity player, struct FodControls *out);
    int32_t (*has_weapon)(uint32_t state, FodWeapon weapon);
    int32_t (*ammo)(uint32_t state, FodWeapon weapon, struct FodAmmo *out);
    int32_t (*set_ammo)(uint32_t state, FodWeapon weapon, struct FodAmmo ammo);
    /**
     * On the host: as the scripts' `giveWeapon`, `takeWeapon` and `switchToWeapon`.
     */
    int32_t (*give_weapon)(FodEntity player, FodWeapon weapon);
    int32_t (*take_weapon)(FodEntity player, FodWeapon weapon);
    int32_t (*switch_weapon)(FodEntity player, FodWeapon weapon);
    /**
     * On the host: puts them somewhere else.
     */
    int32_t (*place)(FodEntity player, struct FodVec3 origin, struct FodVec3 angles);
    /**
     * On the host: shows them a line of text. `place` is a `MessagePlace`.
     */
    int32_t (*tell)(FodEntity player, uint32_t place, const char *text);
    /**
     * The number of a player animation by its name, as in `pb_stand_alert`, or -1.
     */
    int32_t (*animation)(const char *name);
    uint32_t (*animation_name)(int32_t animation, char *out, uint32_t size);
} FodPlayers;

/**
 * Weapons, by their names and the words of their files (`weapons/mp/...`).
 */
typedef struct FodWeapons {
    uint32_t size;
    /**
     * The highest number.
     */
    int32_t (*count)(void);
    /**
     * By the name of its file, as in `m1garand_mp`, or 0.
     */
    FodWeapon (*find)(const char *name);
    uint32_t (*name)(FodWeapon weapon, char *out, uint32_t size);
    /**
     * A field of the weapon by its word in the file, as in `damage` or `moveSpeedScale`. Times are in seconds, as
     * there. Words that mean one of a list are numbers here.
     */
    int32_t (*get)(FodWeapon weapon, const char *field, double *out);
    /**
     * Changes it for this match, for the host's part of the game and this computer's.
     */
    int32_t (*set)(FodWeapon weapon, const char *field, double value);
    uint32_t (*get_text)(FodWeapon weapon, const char *field, char *out, uint32_t size);
    /**
     * What the weapon's file itself says for a word, also one the game does not know.
     */
    uint32_t (*file_text)(FodWeapon weapon, const char *word, char *out, uint32_t size);
} FodWeapons;

/**
 * What a line through the world met.
 */
typedef struct FodTrace {
    /**
     * How far it went: 1 is all of the way.
     */
    float fraction;
    struct FodVec3 end;
    /**
     * Which way the surface faces.
     */
    struct FodVec3 normal;
    /**
     * What the surface is and what is behind it, as bits of the game's own.
     */
    uint32_t surface_flags;
    uint32_t contents;
    /**
     * What was hit, or `NOBODY`. The map itself is `WORLD`.
     */
    FodEntity entity;
    /**
     * `HitLocation`, if it was a player.
     */
    uint32_t hit_location;
    /**
     * It began inside something, or never left it.
     */
    int32_t start_solid;
    int32_t all_solid;
} FodTrace;

/**
 * Somebody is to be hurt.
 */
typedef struct FodHurt {
    uint32_t size;
    FodEntity victim;
    FodEntity attacker;
    FodEntity inflictor;
    FodWeapon weapon;
    int32_t damage;
    int32_t flags;
    /**
     * As in `MOD_RIFLE_BULLET`; null for `MOD_UNKNOWN`.
     */
    const char *means;
    uint32_t hit_location;
    struct FodVec3 point;
    struct FodVec3 direction;
} FodHurt;

/**
 * What happens in the world, on the host.
 */
typedef struct FodWorld {
    uint32_t size;
    /**
     * The match's clock, in milliseconds.
     */
    int32_t (*time)(void);
    /**
     * The name of the map, as in `mp_carentan`.
     */
    uint32_t (*map)(char *out, uint32_t size);
    /**
     * Sends a line, or a box if `mins` and `maxs` are not null, through the world. `mask` says what stops it: 0 is
     * what stops a bullet.
     */
    int32_t (*trace)(struct FodVec3 start,
                     struct FodVec3 end,
                     const struct FodVec3 *mins,
                     const struct FodVec3 *maxs,
                     FodEntity skip,
                     uint32_t mask,
                     struct FodTrace *out);
    int32_t (*hurt)(const struct FodHurt *hurt);
    /**
     * As the scripts' `radiusDamage`.
     */
    int32_t (*explode)(struct FodVec3 origin, float radius, float inner, float outer, FodEntity attacker);
    /**
     * Shoots a bullet as if `attacker` had, from any place.
     */
    int32_t (*shoot)(FodEntity attacker,
                     FodWeapon weapon,
                     struct FodVec3 start,
                     struct FodVec3 direction,
                     int32_t damage);
    /**
     * Plays a sound everybody near can hear, from an entity or, with `NOBODY`, at a place.
     */
    int32_t (*sound)(const char *alias, FodEntity entity, struct FodVec3 origin);
    /**
     * Shows an effect of the game's (`fx/...efx`). It must be known since the map was set up (`prepare_effect`).
     */
    int32_t (*effect)(const char *name, struct FodVec3 origin, struct FodVec3 direction);
    /**
     * In `MapStart`: what will be needed later.
     */
    int32_t (*prepare_effect)(const char *name);
    int32_t (*prepare_model)(const char *name);
    int32_t (*prepare_weapon)(const char *name);
} FodWorld;

/**
 * One call of a function the plugin gave to the scripts.
 */
typedef struct FodScriptCall {
    uint8_t _private[0];
} FodScriptCall;

typedef void (*FodScriptCallback)(struct FodScriptCall *call, void *user);

/**
 * The game's scripts (`.gsc`), on the host.
 */
typedef struct FodScripts {
    uint32_t size;
    /**
     * Gives the scripts a new function, or takes the place of one of the game's. Only while the plugin is loaded. The
     * name is in small letters.
     */
    int32_t (*add_function)(struct FodMod *me, const char *name, FodScriptCallback callback, void *user);
    /**
     * The same for one that is called on an entity, as in `player sprint(true)`.
     */
    int32_t (*add_method)(struct FodMod *me, const char *name, FodScriptCallback callback, void *user);
    /**
     * The entity a method was called on.
     */
    FodEntity (*entity)(struct FodScriptCall *call);
    uint32_t (*count)(struct FodScriptCall *call);
    /**
     * `ScriptType` of argument `n`, counted from 0.
     */
    uint32_t (*kind)(struct FodScriptCall *call, uint32_t n);
    /**
     * These end the call with an error in the script if the argument is something else.
     */
    int32_t (*get_int)(struct FodScriptCall *call, uint32_t n);
    float (*get_float)(struct FodScriptCall *call, uint32_t n);
    uint32_t (*get_text)(struct FodScriptCall *call, uint32_t n, char *out, uint32_t size);
    struct FodVec3 (*get_vec3)(struct FodScriptCall *call, uint32_t n);
    FodEntity (*get_entity)(struct FodScriptCall *call, uint32_t n);
    /**
     * What the script gets for its call: the last of these, or nothing.
     */
    void (*give_int)(struct FodScriptCall *call, int32_t value);
    void (*give_float)(struct FodScriptCall *call, float value);
    void (*give_text)(struct FodScriptCall *call, const char *value);
    void (*give_vec3)(struct FodScriptCall *call, struct FodVec3 value);
    void (*give_entity)(struct FodScriptCall *call, FodEntity value);
    /**
     * Stops the script with an error, when the callback returns.
     */
    void (*error)(struct FodScriptCall *call, const char *text);
    /**
     * As the scripts' `notify`, for those that wait for it on an entity.
     */
    int32_t (*notify)(FodEntity entity, const char *name);
} FodScripts;

/**
 * Red, green, blue and how solid, each from 0 to 1.
 */
typedef struct FodColor {
    float r;
    float g;
    float b;
    float a;
} FodColor;

/**
 * Drawing flat things over the picture, in the events `HudDraw`, `HudPart` and `MenuDraw`. Places and sizes are on a
 * screen of 640 by 480, whatever the window is, with 0 at the left and the top.
 */
typedef struct FodScreen {
    uint32_t size;
    /**
     * The size of the game's picture in real points.
     */
    int32_t (*points)(float *width, float *height);
    /**
     * A picture of the game's or of a mod's files, as in `gfx/hud/hud@health_back.dds`, or a shader. 0 if there is no
     * room for more. Ask for it once, not in every picture.
     */
    int32_t (*picture)(const char *name);
    /**
     * A picture of the plugin's own, from four bytes (red, green, blue, solid) for each point, by rows from the top.
     * Its sides must be powers of two up to 1024. The same name again is the first one.
     */
    int32_t (*picture_from)(struct FodMod *me, const char *name, uint32_t width, uint32_t height, const uint8_t *rgba);
    void (*draw)(int32_t picture, float x, float y, float width, float height, struct FodColor color);
    /**
     * A part of a picture, from 0 to 1.
     */
    void (*draw_part)(int32_t picture,
                      float x,
                      float y,
                      float width,
                      float height,
                      float left,
                      float top,
                      float right,
                      float bottom,
                      struct FodColor color);
    /**
     * Turned about its middle, in degrees.
     */
    void (*draw_turned)(int32_t picture,
                        float x,
                        float y,
                        float width,
                        float height,
                        float degrees,
                        struct FodColor color);
    void (*fill)(float x, float y, float width, float height, struct FodColor color);
    /**
     * `y` is the line the letters stand on; `height` is that of a line of text, as in 12; `align` is an `Align`.
     */
    void (*text)(const char *text, float x, float y, float height, uint32_t align, struct FodColor color);
    /**
     * How wide a text will be.
     */
    float (*text_width)(const char *text, float height);
    /**
     * Where a place in the world is on this screen. 0 if it is behind the eye.
     */
    int32_t (*from_world)(struct FodVec3 place, float *x, float *y);
} FodScreen;

/**
 * A corner of something drawn in the world.
 */
typedef struct FodCorner {
    struct FodVec3 place;
    /**
     * Of the picture, from 0 to 1.
     */
    float s;
    float t;
    struct FodColor color;
} FodCorner;

/**
 * Adding to the picture of the world, in the event `SceneDraw`, for one picture at a time.
 */
typedef struct FodScene {
    uint32_t size;
    /**
     * A model of the game's or of a mod's files, as in `xmodel/crate_misc1`. 0 if there is none.
     */
    int32_t (*model)(const char *name);
    int32_t (*draw_model)(int32_t model,
                          struct FodVec3 origin,
                          struct FodVec3 angles,
                          float scale,
                          struct FodColor color);
    /**
     * Lights what is up to `radius` units from `origin`, in this picture only.
     */
    int32_t (*light)(struct FodVec3 origin, float radius, struct FodColor color);
    /**
     * A flat shape of up to 64 corners in order, with a picture or shader from `Screen::picture`.
     */
    int32_t (*polygon)(int32_t picture, const struct FodCorner *corners, uint32_t count);
    /**
     * On this computer alone: shows an effect of the game's.
     */
    int32_t (*effect)(const char *name, struct FodVec3 origin, struct FodVec3 direction);
    /**
     * On this computer alone: plays a sound, at a place or, if `origin` is null, for the player.
     */
    int32_t (*sound)(const char *alias, const struct FodVec3 *origin);
    /**
     * Shakes the view for a while.
     */
    int32_t (*shake)(struct FodVec3 origin, float radius, float strength, int32_t milliseconds);
} FodScene;

/**
 * The game's menus (`.menu` files). A mod brings its own as files; these open them.
 */
typedef struct FodMenus {
    uint32_t size;
    int32_t (*open)(const char *name);
    int32_t (*close)(const char *name);
    int32_t (*close_all)(void);
    /**
     * Whether any menu has the keys now.
     */
    int32_t (*any)(void);
    /**
     * Has a file of menus read together with the game's, as in `ui_mp/mymod.menu`. Only while the plugin is loaded.
     */
    int32_t (*add_file)(struct FodMod *me, const char *path);
} FodMenus;

typedef void (*FodCommandCallback)(const char *text, void *user);

/**
 * The game's console: its commands and variables.
 */
typedef struct FodConsole {
    uint32_t size;
    /**
     * Runs a command soon, as if it were typed.
     */
    void (*run)(const char *text);
    /**
     * Gives the console a new command. `callback` gets the whole line. A name with `+` before it is called when its
     * key goes down, and one with `-` when it goes up. Only while the plugin is loaded.
     */
    int32_t (*add)(struct FodMod *me, const char *name, FodCommandCallback callback, void *user);
    void (*print)(const char *text);
    /**
     * 0 and `out` left alone if there is no such variable.
     */
    int32_t (*get_number)(const char *name, double *out);
    uint32_t (*get_text)(const char *name, char *out, uint32_t size);
    /**
     * Makes the variable if there is none.
     */
    int32_t (*set)(const char *name, const char *value);
    /**
     * Holds a button of `Button` down for this computer's player, or lets go. The bits for mods too.
     */
    void (*hold)(uint32_t button, int32_t down);
} FodConsole;

/**
 * Files as the game finds them: in archives, mods and folders.
 */
typedef struct FodFiles {
    uint32_t size;
    /**
     * Copies a file's first bytes to `out`. Gives the length of the whole file, or -1. `out` may be null.
     */
    int64_t (*read)(const char *path, uint8_t *out, uint32_t size);
    /**
     * Has the game find this at `path` instead of what is there, whatever kind of file it is. The bytes are copied.
     * Only while the plugin is loaded. A length of 0 with null takes it back.
     */
    int32_t (*replace)(struct FodMod *me, const char *path, const uint8_t *data, uint32_t length);
} FodFiles;

typedef void (*FodMessageCallback)(FodEntity from, const uint8_t *data, uint32_t length, void *user);

/**
 * Words between the plugin on the host and the same one on a player's computer. They arrive, in order, and each may
 * have up to 400 bytes. They are for things that change now and then, not in every step.
 */
typedef struct FodNet {
    uint32_t size;
    /**
     * Has `callback` called for each. `from` is the player on the host, and `NOBODY` on a player's computer. Only while
     * the plugin is loaded.
     */
    int32_t (*on)(struct FodMod *me, FodMessageCallback callback, void *user);
    /**
     * From the host to one player, or with `NOBODY` to all of them.
     */
    int32_t (*to_player)(struct FodMod *me, FodEntity player, const uint8_t *data, uint32_t length);
    int32_t (*to_host)(struct FodMod *me, const uint8_t *data, uint32_t length);
} FodNet;

/**
 * A place on the network: an IPv4 address and a port. Those a provider makes up for the game are ones too.
 */
typedef struct FodAddress {
    /**
     * In the order they are written: 127, 0, 0, 1.
     */
    uint8_t ip[4];
    uint16_t port;
} FodAddress;

/**
 * A room as those outside it see it.
 */
typedef struct FodRoomInfo {
    /**
     * Made up by the one who keeps it, and the same for as long as it is there.
     */
    uint64_t id;
    /**
     * The name of whoever keeps it.
     */
    const char *owner;
    uint32_t players;
    uint32_t max;
    uint32_t flags;
    /**
     * The rest of what the game wrote about it for those outside, in the game's own form: for a provider to carry as
     * it is.
     */
    const uint8_t *rest;
    uint32_t rest_length;
} FodRoomInfo;

/**
 * A request for the game's leaderboards (`Provider::score`). On Friends of Duty's own there is one board, 0: the
 * score is the kills of a whole career, and the first 4 bytes of what is kept beside it, highest first, its deaths.
 */
typedef struct FodScoreAsk {
    /**
     * `SCORE_RECORD`, `SCORE_RANGE` or `SCORE_PLAYERS`.
     */
    uint32_t kind;
    uint32_t board;
    /**
     * To record: the score, and what the game keeps beside it (at most 64 bytes).
     */
    int64_t score;
    const uint8_t *info;
    uint32_t info_length;
    /**
     * A range: from which place (1 is the best), and how many rows. The rows of players: how many names.
     */
    uint32_t first;
    uint32_t count;
    /**
     * The rows of players: `count` names, each ending with a 0.
     */
    const char *const *names;
} FodScoreAsk;

/**
 * The answer to a `ScoreAsk` (`Provider::scored`).
 */
typedef struct FodScoreAnswer {
    uint32_t kind;
    uint32_t number;
    uint32_t rows;
} FodScoreAnswer;

/**
 * A row of a leaderboard.
 */
typedef struct FodScoreRow {
    /**
     * 0 for a player that was asked for and has no score: nothing else of the row is read.
     */
    uint32_t has;
    /**
     * Its place in the list, one after another, and its rank, which equal scores share.
     */
    uint32_t place;
    uint32_t rank;
    uint32_t info_length;
    int64_t score;
    /**
     * When it was recorded, in milliseconds since 1970.
     */
    uint64_t at;
    /**
     * The player's name, ending with a 0.
     */
    uint8_t name[48];
    /**
     * What the game keeps beside the score.
     */
    uint8_t info[64];
} FodScoreRow;

/**
 * Another network for the game's rooms than the local one, as a plugin brings it (`Rooms::provide`): playing online,
 * for example. The game's rooms, members and lines stay the game's. A provider finds rooms, hears of the room this
 * computer keeps, says who may come into it, and carries every datagram both ways. It may change them on the way (to
 * encrypt them) and send them by another path. It tells players apart by addresses it makes up, and those are all the
 * game ever sees of them.
 *
 * The game calls these functions on the network's thread and on its main thread, with `user`. They must be quick, and
 * they may use only the functions of `Rooms` that any thread may use.
 */
typedef struct FodProvider {
    uint32_t size;
    void *user;
    /**
     * The game's socket is ready, at `port`: `Rooms::send` works from now on. First of all, and once.
     */
    void (*start)(void *user, uint32_t port);
    /**
     * A datagram came to the game's socket. To have the game read another one in its place, the provider writes it to
     * `out`, which has room for `out_size` bytes, puts its length in `out_length` and where it is from in `from`, and
     * gives `Inbound::Give`.
     */
    uint32_t (*inbound)(void *user,
                        const uint8_t *data,
                        uint32_t length,
                        struct FodAddress *from,
                        uint8_t *out,
                        uint32_t out_size,
                        uint32_t *out_length);
    /**
     * The game sends a datagram. 1: the provider sent it, its own way. 0: the game sends it as it is.
     */
    int32_t (*outbound)(void *user, const uint8_t *data, uint32_t length, struct FodAddress to);
    /**
     * Every few milliseconds, on the network's thread.
     */
    void (*tick)(void *user);
    /**
     * The game looks for rooms. The provider answers with `Rooms::found` and the same `request`, when it can. 0: the
     * local network is searched instead.
     */
    int32_t (*search)(void *user, uint32_t request);
    /**
     * The room this computer keeps, each time what others see of it changes; null when it keeps none any more.
     */
    void (*keeping)(void *user, const struct FodRoomInfo *room);
    /**
     * Whether the one at `from` may come into this computer's room by the name `name`: 1 or 0.
     */
    int32_t (*admit)(void *user, struct FodAddress from, const char *name);
    /**
     * The line to the one at `from` ended: a guest of this computer's, or the one whose room it was in. What the game
     * still sends them, a goodbye, is to go out. `kicked` is 1 if this computer put them out.
     */
    void (*gone)(void *user, struct FodAddress from, int32_t kicked);
    /**
     * Milliseconds to wait for the answer to a join, as finding a path can take a while. 0: as on the local network.
     */
    uint32_t patience;
    /**
     * The player asks to invite friends into the room they are in; on the console, a screen of its own. 1: the
     * provider shows one of its own (a menu, for example). 0: the game is told nobody can be invited.
     */
    int32_t (*invite)(void *user);
    /**
     * The player's friends: their names, each ending with a 0, one after another in `out`, which has room for `size`
     * bytes. Gives how many; -1 when there is no list of friends, as on a console that is signed out.
     */
    int32_t (*friends)(void *user, char *out, uint32_t size);
    /**
     * A request of the game's for its leaderboards. Gives a ticket for `scored`, or 0 when the provider keeps none
     * (the game is then told the player is signed out).
     */
    uint32_t (*score)(void *user, const struct FodScoreAsk *ask);
    /**
     * The answer for a ticket of `score`, once there is one: 1, with `answer` filled in and at most `room` rows
     * written to `rows`. 0 while there is none yet. Each answer is given once.
     */
    int32_t (*scored)(void *user,
                      uint32_t ticket,
                      struct FodScoreAnswer *answer,
                      struct FodScoreRow *rows,
                      uint32_t room);
} FodProvider;

/**
 * A room a search found, and where its keeper is for the game: an address the provider made up.
 */
typedef struct FodFoundRoom {
    struct FodRoomInfo room;
    struct FodAddress at;
} FodFoundRoom;

/**
 * How players find each other and reach each other.
 */
typedef struct FodRooms {
    uint32_t size;
    /**
     * Has `provider` find rooms and carry the game's datagrams, instead of the local network. The table is copied, and
     * the provider's functions are called for as long as the program runs. Only one plugin may, and only while it is
     * loaded.
     */
    int32_t (*provide)(struct FodMod *me, const struct FodProvider *provider);
    /**
     * The name others see for this computer's player: 3 to 16 letters, digits, `-` and `_`. Only while the plugin is
     * loaded.
     */
    int32_t (*set_name)(struct FodMod *me, const char *name);
    /**
     * Sends a datagram from the game's socket as it is, once `Provider::start` was called. Any thread.
     */
    int32_t (*send)(const uint8_t *data, uint32_t length, struct FodAddress to);
    /**
     * Answers `Provider::search`. Any thread.
     */
    int32_t (*found)(uint32_t request, const struct FodFoundRoom *rooms, uint32_t count);
    /**
     * The keeper of the room the game wants into, at `at`, cannot be reached: the join ends now instead of when the
     * game stops waiting. `refused` is 1 if the keeper would not have this player. Any thread.
     */
    int32_t (*unreachable)(struct FodAddress at, int32_t refused);
    /**
     * Answers `Provider::search` with the one room the player chose, as when they took an invitation to it: the game
     * is shown it whatever the search asked for. Any thread.
     */
    int32_t (*chosen)(uint32_t request, const struct FodFoundRoom *room);
} FodRooms;

/**
 * Everything the game offers. Each table begins with its own size in bytes.
 */
typedef struct FodApi {
    uint32_t size;
    /**
     * `ABI` of the game.
     */
    uint32_t abi;
    /**
     * The version of Friends of Duty.
     */
    const char *version;
    const struct FodCore *core;
    const struct FodMemory *memory;
    const struct FodHooks *hooks;
    const struct FodEvents *events;
    const struct FodEntities *entities;
    const struct FodPlayers *players;
    const struct FodWeapons *weapons;
    const struct FodWorld *world;
    const struct FodScripts *scripts;
    const struct FodScreen *screen;
    const struct FodScene *scene;
    const struct FodMenus *menus;
    const struct FodConsole *console;
    const struct FodFiles *files;
    const struct FodNet *net;
    const struct FodRooms *rooms;
} FodApi;

/**
 * The function every plugin has, by the name `fod_plugin_load`. It asks for the events and hooks it wants, which it
 * can only do here, and gives 1. If it gives 0, the plugin is not used and the player is told why (`Core::fail`).
 */
typedef int32_t (*FodLoad)(const struct FodApi *api, struct FodMod *me);

/**
 * A step of the match.
 */
typedef struct FodServerFrame {
    struct FodHead head;
    /**
     * The match's own clock, in milliseconds.
     */
    int32_t time;
} FodServerFrame;

typedef struct FodMapStart {
    struct FodHead head;
    /**
     * As in `mp_carentan`.
     */
    const char *map;
    /**
     * As in `sd`.
     */
    const char *game_type;
    /**
     * 1 if the same map begins again without being loaded.
     */
    int32_t restart;
} FodMapStart;

typedef struct FodMapEnd {
    struct FodHead head;
    int32_t restart;
} FodMapEnd;

typedef struct FodPlayerNote {
    struct FodHead head;
    FodEntity player;
} FodPlayerNote;

typedef struct FodPlayerSpawn {
    struct FodHead head;
    FodEntity player;
    struct FodVec3 origin;
    struct FodVec3 angles;
} FodPlayerSpawn;

/**
 * Somebody or something is hurt.
 */
typedef struct FodDamage {
    struct FodHead head;
    FodEntity victim;
    /**
     * Who did it, or `NOBODY`.
     */
    FodEntity attacker;
    /**
     * What did it: the grenade itself, or the same as the attacker.
     */
    FodEntity inflictor;
    FodWeapon weapon;
    /**
     * How much. For a player this already counts where the hit was, and can be changed before.
     */
    int32_t damage;
    /**
     * How much it was before that.
     */
    int32_t base_damage;
    /**
     * What the place it hit counts, as in 1.5 for a head.
     */
    float location_scale;
    /**
     * `HitLocation`.
     */
    uint32_t hit_location;
    /**
     * The same as a word, as in `left_leg_lower`.
     */
    const char *hit_location_name;
    /**
     * How, by its number, and as a word: `MOD_RIFLE_BULLET`.
     */
    int32_t means;
    const char *means_name;
    int32_t flags;
    /**
     * Where it hit, if `has_point`.
     */
    struct FodVec3 point;
    int32_t has_point;
    /**
     * Which way it went, of length 1, if `has_direction`.
     */
    struct FodVec3 direction;
    int32_t has_direction;
    /**
     * The victim's health before, and after it in `Phase::After`. The game's scripts have the last word on it.
     */
    int32_t health_before;
    int32_t health_after;
} FodDamage;

typedef struct FodPlayerThink {
    struct FodHead head;
    FodEntity player;
    /**
     * Can be changed before.
     */
    struct FodControls controls;
} FodPlayerThink;

typedef struct FodChat {
    struct FodHead head;
    FodEntity player;
    /**
     * 1 if only the player's own side reads it.
     */
    int32_t team;
    /**
     * Can be pointed at another text before, which must stay until the event is over.
     */
    const char *text;
} FodChat;

typedef struct FodPlayerCommand {
    struct FodHead head;
    FodEntity player;
    /**
     * The first word, and all of it.
     */
    const char *name;
    const char *text;
} FodPlayerCommand;

/**
 * One step of a player's moving.
 */
typedef struct FodMove {
    struct FodHead head;
    FodEntity player;
    /**
     * `Side`.
     */
    uint32_t side;
    /**
     * Where the game keeps this player's state now: for `Players::state_get_*`.
     */
    uint32_t state;
    /**
     * Can be changed before.
     */
    struct FodControls controls;
    /**
     * Before: as it is. After: what came of it. Both can be changed.
     */
    struct FodVec3 origin;
    struct FodVec3 velocity;
} FodMove;

/**
 * How fast a player may go in this step.
 */
typedef struct FodMoveSpeed {
    struct FodHead head;
    FodEntity player;
    uint32_t side;
    uint32_t state;
    struct FodControls controls;
    /**
     * `Stance`.
     */
    uint32_t stance;
    /**
     * How far the weapon is raised to the eye, from 0 to 1.
     */
    float aim;
    int32_t on_ground;
    /**
     * 1. Change it before: 2 is twice as fast as the game would have it, whatever that is just now. `cancel` is 0.
     */
    float scale;
} FodMoveSpeed;

typedef struct FodJump {
    struct FodHead head;
    FodEntity player;
    uint32_t side;
    uint32_t state;
    /**
     * Before: 0. The player asks to jump, which the game may still refuse. After: they do; this is how fast they go up,
     * in units a second, and can be changed.
     */
    float speed;
} FodJump;

/**
 * A part of the player's body is given an animation.
 */
typedef struct FodAnimation {
    struct FodHead head;
    FodEntity player;
    uint32_t side;
    uint32_t state;
    /**
     * 1 legs, 2 body, 3 both.
     */
    uint32_t part;
    /**
     * The animation's number (`Players::animation`). Can be changed before.
     */
    int32_t animation;
} FodAnimation;

typedef struct FodFire {
    struct FodHead head;
    FodEntity player;
    FodWeapon weapon;
    /**
     * Where the muzzle is and which way it points.
     */
    struct FodVec3 muzzle;
    struct FodVec3 direction;
    /**
     * How far the weapon is raised to the eye, from 0 to 1.
     */
    float aim;
} FodFire;

/**
 * One bullet. One that goes through something flies on as another one.
 */
typedef struct FodBullet {
    struct FodHead head;
    FodEntity attacker;
    FodWeapon weapon;
    /**
     * From where to where it would go if nothing were in the way. Can be changed before.
     */
    struct FodVec3 start;
    struct FodVec3 end;
    /**
     * At the muzzle. Can be changed before.
     */
    int32_t damage;
    /**
     * How many things it has gone through already.
     */
    int32_t passed;
    /**
     * After: what it met.
     */
    struct FodTrace trace;
} FodBullet;

typedef struct FodMelee {
    struct FodHead head;
    FodEntity player;
    FodWeapon weapon;
    struct FodVec3 start;
    struct FodVec3 direction;
} FodMelee;

typedef struct FodLaunch {
    struct FodHead head;
    /**
     * Who threw or shot it.
     */
    FodEntity owner;
    FodWeapon weapon;
    struct FodVec3 origin;
    /**
     * Units a second. Can be changed before.
     */
    struct FodVec3 velocity;
    /**
     * After: the thing that flies.
     */
    FodEntity entity;
} FodLaunch;

typedef struct FodExplosion {
    struct FodHead head;
    struct FodVec3 origin;
    FodEntity attacker;
    /**
     * How much it hurts in the middle and at the edge, and how far that is. Can be changed before.
     */
    float inner_damage;
    float outer_damage;
    float radius;
    int32_t means;
} FodExplosion;

typedef struct FodNotify {
    struct FodHead head;
    /**
     * Who it is about, or `NOBODY` if that is no entity.
     */
    FodEntity entity;
    const char *name;
} FodNotify;

/**
 * A picture is made.
 */
typedef struct FodFrame {
    struct FodHead head;
    /**
     * The match's clock as the picture shows it, in milliseconds, and how long the last one was.
     */
    int32_t time;
    int32_t step;
} FodFrame;

typedef struct FodView {
    struct FodHead head;
    /**
     * The eye. All of it can be changed after.
     */
    struct FodVec3 origin;
    struct FodVec3 angles;
    /**
     * How wide and how high the view is, in degrees.
     */
    float fov_x;
    float fov_y;
    /**
     * Whose eyes these are.
     */
    FodEntity player;
} FodView;

typedef struct FodViewWeapon {
    struct FodHead head;
    FodEntity player;
    FodWeapon weapon;
    /**
     * Where the weapon is and which way it points. Can be changed before.
     */
    struct FodVec3 origin;
    struct FodVec3 angles;
    /**
     * How far it is raised to the eye, from 0 to 1.
     */
    float aim;
} FodViewWeapon;

typedef struct FodHudPart {
    struct FodHead head;
    /**
     * `Part`, or `Part::Piece` and the piece's `ownerdraw` number.
     */
    uint32_t part;
    /**
     * Where a piece is, on a screen of 640 by 480. All 0 for the others.
     */
    float x;
    float y;
    float width;
    float height;
} FodHudPart;

typedef struct FodEntityEvent {
    struct FodHead head;
    FodEntity entity;
    /**
     * The game's number for what happened, and one more number about it.
     */
    int32_t event;
    int32_t about;
} FodEntityEvent;

typedef struct FodMessage {
    struct FodHead head;
    /**
     * `MessagePlace`.
     */
    uint32_t place;
    /**
     * Can be pointed at another text before, but not for `Kills`: that is the names of the two, with a new line between
     * them, and can only be cancelled.
     */
    const char *text;
} FodMessage;

typedef struct FodServerCommand {
    struct FodHead head;
    const char *text;
} FodServerCommand;

typedef struct FodSound {
    struct FodHead head;
    /**
     * The sound's name in the game's lists. Can be pointed at another one before.
     */
    const char *alias;
    /**
     * What makes it.
     */
    FodEntity entity;
    struct FodVec3 origin;
    int32_t has_origin;
} FodSound;

typedef struct FodMenu {
    struct FodHead head;
    const char *name;
} FodMenu;

typedef struct FodKey {
    struct FodHead head;
    /**
     * The game's number for the key (docs/MODS.md), and whether it goes down.
     */
    int32_t key;
    int32_t down;
} FodKey;

/**
 * The game reads a file.
 */
typedef struct FodFileRead {
    struct FodHead head;
    /**
     * As in `maps/mp/gametypes/sd.gsc`.
     */
    const char *path;
    /**
     * After: what is in it, or null if there is no such file. Point it at other bytes to change that; they are copied
     * when the event is over.
     */
    const uint8_t *data;
    uint32_t length;
} FodFileRead;

#endif  /* FOD_PLUGIN_H */
