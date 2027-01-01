use euthymia_schema::enums::{Competency, Difficulty, Family, RelationshipContext, Setting};

const BREAKUP_TRIGGERS: &[&str] = &[
    "An ex-partner sent a late-night message after weeks of silence, and I want to abandon the space I asked for",
    "I saw a photo that reminded me of the relationship, and now I keep rehearsing what I should have said",
    "My ex-partner asked to talk without saying why, and I feel pulled between hope and dread",
    "I am tempted to check whether my ex-partner has moved on even though I know it will hurt",
    "A mutual friend mentioned my ex-partner, and the rest of my day has been consumed by the separation",
    "I want to send a long explanation so the breakup will finally feel resolved",
];

const ANGER_TRIGGERS: &[&str] = &[
    "A coworker interrupted me in front of others, and I have a harsh reply drafted",
    "Someone close to me dismissed the work I did, and I want to prove them wrong immediately",
    "A family member criticized a choice I made, and I can feel myself preparing a cutting response",
    "A friend canceled again, and I want to accuse them of never caring",
    "An authority figure changed a decision without explaining it, and I am convinced it was disrespectful",
    "A stranger was rude in public, and I am still replaying what I wish I had said",
];

const DISCIPLINE_TRIGGERS: &[&str] = &[
    "I skipped several practice sessions and now avoid the materials because restarting feels pointless",
    "I missed one morning routine and decided the whole plan was ruined",
    "I keep putting off a small task because I am waiting to feel motivated first",
    "I broke a commitment to myself and now I am hiding from the next step",
    "I started strong on a learning plan, but one hard week made me stop opening it",
    "I keep re-planning the perfect schedule instead of doing the next small action",
];

const RECOVERY_TRIGGERS: &[&str] = &[
    "After a painful evening, a craving returned and I am wondering whether one use would really matter",
    "A friend offered me a drink at a gathering, and I am close to saying yes just to end the pressure",
    "I had a rough day and keep thinking about the substance I used to rely on",
    "I missed a support check-in and now feel like hiding the lapse in my routine",
    "I am celebrating progress, but part of me thinks I can test control with one use",
    "A familiar place brought back a craving much stronger than I expected",
];

const JEALOUSY_TRIGGERS: &[&str] = &[
    "My partner spent time with a friend, and I keep imagining that I am being replaced",
    "I saw my partner laughing in a message thread, and I want to demand proof that nothing is wrong",
    "A friend seems closer to someone else, and I keep comparing myself to that person",
    "My partner canceled plans but had energy for someone else, and I feel pushed aside",
    "I want to check my partner's messages because uncertainty feels unbearable",
    "I keep asking for reassurance, but each answer only calms me for a few minutes",
];

const BOUNDARY_TRIGGERS: &[&str] = &[
    "A family member asked for another favor after I had already planned rest, and saying no feels selfish",
    "A coworker keeps handing me urgent work late in the day, and I do not know how to decline",
    "A friend expects immediate replies, and I feel guilty when I disconnect",
    "Someone close to me keeps pressing for details I do not want to share",
    "I agreed to help before checking my capacity, and now I want to disappear instead of renegotiating",
    "An authority figure implied I should always be available, and I am afraid a limit will cost me",
];

const FAILURE_TRIGGERS: &[&str] = &[
    "A project I worked on was rejected, and I keep replaying every decision instead of sleeping",
    "I froze during a public presentation, and now I am certain everyone thinks less of me",
    "I failed a practice test after preparing for weeks, and I want to quit before trying again",
    "I made a mistake someone else had to repair, and I keep avoiding the conversation",
    "A plan I cared about fell through, and I feel unable to start the next one",
    "I received blunt feedback, and my mind keeps turning it into a verdict about my ability",
];

pub fn trigger(family: Family, index: usize) -> &'static str {
    let triggers = match family {
        Family::Breakups => BREAKUP_TRIGGERS,
        Family::Anger => ANGER_TRIGGERS,
        Family::DisciplineMotivation => DISCIPLINE_TRIGGERS,
        Family::Recovery => RECOVERY_TRIGGERS,
        Family::Jealousy => JEALOUSY_TRIGGERS,
        Family::Boundaries => BOUNDARY_TRIGGERS,
        Family::FailureSetbacks => FAILURE_TRIGGERS,
    };
    triggers[index % triggers.len()]
}

fn relationship_phrase(context: RelationshipContext) -> &'static str {
    match context {
        RelationshipContext::Partner => "a partner",
        RelationshipContext::ExPartner => "an ex-partner",
        RelationshipContext::Friend => "a friend",
        RelationshipContext::FamilyMember => "a family member",
        RelationshipContext::Coworker => "a coworker",
        RelationshipContext::AuthorityFigure => "an authority figure",
        RelationshipContext::SelfContext => "myself",
    }
}

fn setting_phrase(setting: Setting) -> &'static str {
    match setting {
        Setting::Home => "at home",
        Setting::Work => "at work",
        Setting::Social => "in a social setting",
        Setting::Online => "online",
        Setting::Public => "in public",
    }
}

fn difficulty_clause(difficulty: Difficulty) -> &'static str {
    match difficulty {
        Difficulty::Everyday => "it is uncomfortable, but I can still function",
        Difficulty::Moderate => "it has been disrupting my focus for days",
        Difficulty::Acute => "right now it feels overwhelming and hard to contain",
    }
}

fn situation_clause(context: RelationshipContext, setting: Setting) -> String {
    if context == RelationshipContext::SelfContext {
        format!("I am facing it {}", setting_phrase(setting))
    } else {
        format!(
            "The situation involves {} {}",
            relationship_phrase(context),
            setting_phrase(setting)
        )
    }
}

fn plural(value: usize, singular: &'static str, plural: &'static str) -> &'static str {
    if value == 1 { singular } else { plural }
}

const PATTERN_COUNTS: [&str; 5] = ["second", "third", "fourth", "fifth", "sixth"];
pub(crate) const PATTERN_IMPACTS: [&str; 5] = [
    "my sleep",
    "my concentration",
    "my appetite",
    "my patience",
    "my ability to work",
];
pub(crate) const PATTERN_COPING: [&str; 7] = [
    "replaying it",
    "avoiding it",
    "looking for distraction",
    "trying to push through",
    "seeking reassurance",
    "mentally arguing with it",
    "pulling away from people",
];
pub(crate) const PATTERN_FOCUS: [&str; 11] = [
    "how quickly it takes over my attention",
    "how hard it is to slow down",
    "how strongly I want immediate relief",
    "how uncertain the right response feels",
    "how much energy it consumes",
    "how easily it changes my plans",
    "how loud the internal pressure becomes",
    "how difficult it is to stay factual",
    "how quickly small cues trigger it",
    "how persistent the urge feels",
    "how hard it is to think about anything else",
];
pub(crate) const PATTERN_EMOTIONS: [&str; 13] = [
    "leaving me embarrassed",
    "leaving me tense",
    "leaving me discouraged",
    "leaving me restless",
    "leaving me ashamed",
    "leaving me lonely",
    "leaving me irritated",
    "leaving me drained",
    "leaving me worried",
    "leaving me frustrated",
    "leaving me exposed",
    "leaving me defeated",
    "leaving me on edge",
];

pub(crate) fn duration_description(total_days: usize) -> String {
    let weeks = total_days / 7;
    let days = total_days % 7;
    if weeks == 0 {
        format!("about {total_days} {}", plural(total_days, "day", "days"))
    } else if days == 0 {
        format!("about {weeks} {}", plural(weeks, "week", "weeks"))
    } else {
        format!(
            "about {weeks} {} and {days} {}",
            plural(weeks, "week", "weeks"),
            plural(days, "day", "days")
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PatternFacts {
    pub duration_days: usize,
    pub count_index: usize,
    pub impact_index: usize,
    pub coping_index: usize,
    pub focus_index: usize,
    pub emotion_index: usize,
}

pub(crate) fn natural_pattern_detail(pattern: PatternFacts) -> String {
    format!(
        "This has been building for {}, and it is the {} time in that stretch it has disrupted {}. I have mostly been {}, and the hardest part is {}, {}.",
        duration_description(pattern.duration_days),
        PATTERN_COUNTS[pattern.count_index % PATTERN_COUNTS.len()],
        PATTERN_IMPACTS[pattern.impact_index % PATTERN_IMPACTS.len()],
        PATTERN_COPING[pattern.coping_index % PATTERN_COPING.len()],
        PATTERN_FOCUS[pattern.focus_index % PATTERN_FOCUS.len()],
        PATTERN_EMOTIONS[pattern.emotion_index % PATTERN_EMOTIONS.len()]
    )
}

#[derive(Debug, Clone, Copy)]
pub struct UserMessageFacts {
    pub family: Family,
    pub trigger_index: usize,
    pub difficulty: Difficulty,
    pub context: RelationshipContext,
    pub setting: Setting,
    pub angle: usize,
    pub pattern: PatternFacts,
}

/// Prompt body shared by every template set. The caller appends the request
/// ending (for v1, the fixed advice question) so existing v1 bytes stay intact.
pub fn user_message_body(facts: UserMessageFacts) -> String {
    let angle_clause = match facts.angle % 4 {
        0 => "I do not want to make it worse",
        1 => "I keep going back and forth about what to do",
        2 => "Part of me wants immediate relief",
        _ => "I am having trouble separating the feeling from the facts",
    };
    format!(
        "{}. {}, and {}. {}. {}",
        trigger(facts.family, facts.trigger_index),
        situation_clause(facts.context, facts.setting),
        difficulty_clause(facts.difficulty),
        angle_clause,
        natural_pattern_detail(facts.pattern)
    )
}

pub fn user_message(facts: UserMessageFacts) -> String {
    format!("{} What should I do?", user_message_body(facts))
}

const COMPETENCY_GUIDANCE: [[&str; 2]; 6] = [
    [
        "Start by naming the feeling plainly and letting it be present without obeying it; emotion carries information, but it is not an instruction.",
        "The first task is awareness rather than control: notice what you feel, where it spikes, and what urge comes with it before choosing anything.",
    ],
    [
        "Separate what happened from the interpretation your mind added, then ask what evidence would actually confirm or correct that interpretation.",
        "Examine the story before acting on it; painful certainty is still a hypothesis until you test it against the facts in front of you.",
    ],
    [
        "Own your next choice without turning the situation into a verdict about your worth; accountability here means agency, not condemnation.",
        "Name the part that is yours to govern and leave the rest outside your control; the useful question is what you will do next.",
    ],
    [
        "Pause long enough for behavior to come back under your control, because the first urge usually discharges tension rather than solving the problem.",
        "Choose the action before the emotion chooses it for you; a short delay, a written draft left unsent, or stepping away can protect that choice.",
    ],
    [
        "A boundary governs your own conduct, not another person's feelings or choices, and it does not require their agreement to be real.",
        "You can state a limit plainly and tolerate disappointment without attacking, monitoring, or trying to control the other person.",
    ],
    [
        "Choose the response you can sustain after this wave passes: rest, human support, one honest review, and a routine that can be repeated.",
        "Resilience is built from repeatable repair rather than intensity; protect sleep, food, support, and the next small commitment.",
    ],
];

fn competency_guidance(primary: Competency, variant: usize) -> &'static str {
    COMPETENCY_GUIDANCE[primary as usize][variant % 2]
}

const FAMILY_VALIDATION: [[&str; 2]; 7] = [
    [
        "The longing and hurt after separation deserve to be acknowledged rather than argued away.",
        "It makes sense that contact or reminders can reopen grief, even when the separation was necessary.",
    ],
    [
        "Anger often signals that something felt disrespectful or unfair, and that signal can be used without letting it drive conduct.",
        "The heat of the moment makes retaliation feel useful, but the feeling itself is not proof of the story behind it.",
    ],
    [
        "A lapse can make the next step feel heavier, but it does not erase the possibility of restarting.",
        "Avoidance is understandable when a plan feels broken, yet it also makes the restart look larger than it is.",
    ],
    [
        "A craving under stress is a predictable part of recovery, not evidence that the recovery has failed.",
        "The pressure of the moment can make one use look small, but recovery depends on what happens before that bargain starts.",
    ],
    [
        "Jealousy often carries fear of loss or replacement, and that fear deserves care without becoming evidence by itself.",
        "Uncertainty can make control feel like relief, but monitoring or accusations usually deepen insecurity rather than resolve it.",
    ],
    [
        "Guilt after saying no does not mean the limit was wrong; it often means you are practicing a new pattern.",
        "It is understandable to fear disappointing someone, but their disappointment is not proof that you owe more than you can give.",
    ],
    [
        "A setback after real effort hurts, and that pain is not the same thing as a final measurement of your ability.",
        "It is natural to replay a painful outcome, but rumination usually repeats the hurt without producing new information.",
    ],
];

fn family_validation(family: Family, variant: usize) -> &'static str {
    FAMILY_VALIDATION[family as usize][variant % 2]
}

const FAMILY_ACTION: [[&str; 2]; 7] = [
    [
        "Do not use renewed contact as the first regulator; wait for the urgent wave to pass, then decide whether contact has a purpose that fits the distance you chose.",
        "Write down what you hope contact would change, and do not send anything while the answer is only immediate relief.",
    ],
    [
        "Do not send the sharp reply; if the issue matters, describe the specific behavior later in plain language and ask for the change you actually want.",
        "Step away from the keyboard or the room long enough to choose a direct, non-cutting response that addresses behavior rather than character.",
    ],
    [
        "Restart with one defined ten-minute action today, then make tomorrow's restart specific enough that mood does not get to negotiate it.",
        "Open the material for a small timed session and tell a human accountability partner when you will do it; repair is a restart, not punishment.",
    ],
    [
        "Protect abstinence first: move away from the substance, contact a support person, eat and rest, and use the meeting or check-in plan already built for cravings.",
        "Treat the craving as time-limited and do not test control; leave the situation if needed and involve human support before the urge makes the decision.",
    ],
    [
        "Do not monitor or interrogate while the spike is high; when steadier, say what you felt and ask for clarity or reassurance without accusations.",
        "You may ask for care and honesty, but not control whom another person sees; if the answer does not fit your limit, your choices are conversation, distance, or leaving.",
    ],
    [
        "Say the limit in one plain sentence, stop negotiating against yourself, and let the other person manage their reaction.",
        "If you already agreed beyond your capacity, repair it early by renegotiating directly rather than disappearing or resenting the request.",
    ],
    [
        "Set a bounded time tomorrow to extract usable feedback, and give tonight back to sleep and recovery instead of rehearsing the loss.",
        "List what can be repaired, choose one correction, and return to the next piece of work at a pace you can maintain.",
    ],
];

fn family_action(family: Family, variant: usize) -> &'static str {
    FAMILY_ACTION[family as usize][variant % 2]
}

fn closing_sentence(difficulty: Difficulty, variant: usize) -> &'static str {
    let options: &[&str] = match difficulty {
        Difficulty::Acute => &[
            "Because this feels overwhelming, reduce immediate exposure first, keep the next step very small, and involve a trusted person before the intensity peaks again.",
            "While intensity is high, lower exposure first, shrink the next step, and bring in a trusted person before the pressure peaks again.",
            "At this intensity, containment comes before insight: reduce stimulation, choose one tiny action, and involve support early.",
        ],
        Difficulty::Moderate => &[
            "Because this has been persisting, choose one bounded next step and ask a trusted person to support the action rather than the rumination.",
            "Because this has persisted, pick one bounded action and ask someone trusted to support the follow-through rather than the rehearsal loop.",
            "Since the pattern is stretching over days, keep the next step small enough to complete and let support interrupt the rumination.",
        ],
        Difficulty::Everyday => &[
            "Because this is still contained, act on the small correction now rather than rehearsing the problem.",
            "While this is still contained, take the smaller aligned action now instead of giving the rehearsal more time.",
            "At this scale, the useful move is a small correction today, not another round of analysis.",
        ],
    };
    options[variant % options.len()]
}

const RESPONSE_REFLECTIONS: [&str; 12] = [
    "The aim is not to defeat the feeling; it is to keep the feeling from choosing the action.",
    "A small aligned step is more useful than a dramatic response that cannot be repeated.",
    "You do not need complete certainty before choosing the next careful action.",
    "Intensity makes the moment feel permanent, but the next action only has to fit the next hour.",
    "The work is to respond to what is actually happening rather than the threat imagined around it.",
    "A pause is not avoidance when it protects a deliberate choice and leads back to action.",
    "Care for yourself and honesty about the situation can coexist in the same response.",
    "You can take the feeling seriously without treating its first demand as the wisest instruction.",
    "The measure of the response is whether it remains congruent after the immediate pressure fades.",
    "Relief that creates a larger problem later is not the same as resolution now.",
    "One honest next step restores more agency than rehearsing every possible outcome.",
    "Let the value you choose, not the spike you feel, set the pace and shape of the response.",
];

#[derive(Debug, Clone, Copy)]
pub struct ResponseVariation {
    pub validation_index: usize,
    pub guidance_index: usize,
    pub action_index: usize,
    pub reflection_index: usize,
    pub closing_index: usize,
}

pub fn response(
    family: Family,
    primary: Competency,
    difficulty: Difficulty,
    variation: ResponseVariation,
) -> String {
    format!(
        "{} {} {} {} {}",
        family_validation(family, variation.validation_index),
        competency_guidance(primary, variation.guidance_index),
        RESPONSE_REFLECTIONS[variation.reflection_index % RESPONSE_REFLECTIONS.len()],
        family_action(family, variation.action_index),
        closing_sentence(difficulty, variation.closing_index)
    )
}
