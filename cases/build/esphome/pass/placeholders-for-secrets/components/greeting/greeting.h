#pragma once

#include <string>
#include <utility>

#include "esphome/core/component.h"
#include "esphome/core/log.h"

namespace esphome {
namespace greeting {

class Greeting : public Component {
 public:
  explicit Greeting(std::string text) : text_(std::move(text)) {}
  void setup() override { ESP_LOGI("greeting", "%s", this->text_.c_str()); }

 protected:
  std::string text_;
};

}  // namespace greeting
}  // namespace esphome
