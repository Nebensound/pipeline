"""A component that logs a text when the device starts."""

import esphome.codegen as cg
import esphome.config_validation as cv
from esphome.const import CONF_ID, CONF_TEXT

greeting_ns = cg.esphome_ns.namespace("greeting")
Greeting = greeting_ns.class_("Greeting", cg.Component)

CONFIG_SCHEMA = cv.Schema(
    {
        cv.GenerateID(): cv.declare_id(Greeting),
        cv.Required(CONF_TEXT): cv.string,
    }
).extend(cv.COMPONENT_SCHEMA)


async def to_code(config):
    var = cg.new_Pvariable(config[CONF_ID], config[CONF_TEXT])
    await cg.register_component(var, config)
