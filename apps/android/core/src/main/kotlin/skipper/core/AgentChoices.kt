package skipper.core

import skipper.protocol.*

/** The chosen model, or else the one the agent uses by itself. */
fun AgentOptions.model(settings: ChatSettings): Model? =
    models.firstOrNull { if (settings.model == null) it.isDefault else it.id == settings.model }

/** Such as "Opus, high, fast". Null when the agent offers no choice. */
fun AgentOptions.summary(settings: ChatSettings): String? {
    if (models.isEmpty()) return null
    val model = model(settings)
    return listOfNotNull(
        model?.name ?: settings.model ?: "Default model", settings.effort ?: model?.defaultEffort,
        if (settings.fast == true && model?.supportsFast == true) "fast" else null).joinToString(", ")
}

/** Another model may not have the same effort levels, or no fast mode. */
fun ChatSettings.with(model: Model) = copy(
    model = model.id, effort = effort?.takeIf { it in model.effortLevels },
    fast = fast == true && model.supportsFast == true)
